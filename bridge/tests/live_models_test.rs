//! Manual checks against the real models on the dev Mac (`spec.md` §9, #23).
//! Run with: cargo test --release --test live_models_test -- --ignored --nocapture --test-threads=1

use ptt_bridge::model::{list_models, ModelLoader, ModelManager};
use ptt_bridge::settings::SettingsStore;
use ptt_bridge::status::{BridgeEvent, EventSink};
use ptt_bridge::transcriber::{LocalTranscriber, TranscribeOptions, Transcriber};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::mpsc;

fn models_dir() -> PathBuf {
    dirs_home().join("Library/Application Support/com.pais.handy/models")
}

fn dirs_home() -> PathBuf {
    PathBuf::from(std::env::var("HOME").expect("HOME"))
}

/// Synthesize Swedish speech via macOS `say` + `afconvert` to 16 kHz f32 mono.
fn swedish_speech(phrase: &str) -> Vec<f32> {
    let dir = tempfile::tempdir().unwrap();
    let aiff = dir.path().join("speech.aiff");
    let wav = dir.path().join("speech.wav");
    assert!(Command::new("say")
        .args(["-v", "Alva", "-o"])
        .arg(&aiff)
        .arg(phrase)
        .status()
        .unwrap()
        .success());
    assert!(Command::new("afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
        .arg(&aiff)
        .arg(&wav)
        .status()
        .unwrap()
        .success());
    let bytes = std::fs::read(&wav).unwrap();
    let pos = bytes.windows(4).position(|w| w == b"data").unwrap();
    let len = u32::from_le_bytes(bytes[pos + 4..pos + 8].try_into().unwrap()) as usize;
    ptt_bridge::transcriber::pcm_i16_le_to_f32(&bytes[pos + 8..pos + 8 + len])
}

#[test]
#[ignore = "requires the local models, Apple Metal and macOS say/afconvert"]
fn all_installed_models_load_and_report_vocabulary_support() {
    let dir = models_dir();
    let models = list_models(&dir, Path::new("")).expect("list models");
    assert!(models.len() >= 4, "{models:?}");
    let speech = swedish_speech("Hej, det här är ett svenskt dikteringstest.");
    for entry in models {
        let t0 = Instant::now();
        let model = LocalTranscriber::load_and_warmup(&entry.path, Some("sv"))
            .unwrap_or_else(|e| panic!("{}: {e}", entry.name));
        let load_ms = t0.elapsed().as_millis();
        let t1 = Instant::now();
        let text = model
            .transcribe(
                &speech,
                &TranscribeOptions {
                    language: None,
                    vocabulary: &[],
                },
            )
            .unwrap();
        println!(
            "MODEL {} | load+warmup {load_ms} ms | vocabulary {} | auto-language transcript {} ms: {text:?}",
            entry.name,
            model.supports_vocabulary(),
            t1.elapsed().as_millis()
        );
        assert!(
            text.to_lowercase().contains("svensk"),
            "{}: {text}",
            entry.name
        );
    }
}

#[tokio::test(flavor = "multi_thread")]
#[ignore = "requires the local models, Apple Metal and macOS say/afconvert"]
async fn hot_swaps_pianissimo_to_whisper_while_serving() {
    let dir = tempfile::tempdir().unwrap();
    let config_path = dir.path().join("config.toml");
    let pianissimo = models_dir().join("pianissimo-sv-Q8_0.gguf");
    let whisper = models_dir().join("kb-whisper-small-q5_0.bin");
    std::fs::write(
        &config_path,
        format!(
            "auth_token = \"tok\"\nlanguage = \"auto\"\nmodel_path = \"{}\"\n",
            pianissimo.display()
        ),
    )
    .unwrap();
    let (store, _) = SettingsStore::load_or_create(&config_path).unwrap();
    let store = Arc::new(store);

    let loader: ModelLoader = Arc::new(|path: &Path| {
        Ok(Arc::new(LocalTranscriber::load_and_warmup(path, None)?) as Arc<dyn Transcriber>)
    });
    let initial = loader(&pianissimo).expect("load Pianissimo");
    let (tx, mut events) = mpsc::unbounded_channel();
    let manager = ModelManager::start(
        initial,
        pianissimo.clone(),
        Arc::clone(&store),
        loader,
        EventSink::new(tx),
    );
    let slot = manager.slot();
    let speech = swedish_speech("Hej, det här är ett svenskt dikteringstest.");
    let options = TranscribeOptions {
        language: None,
        vocabulary: &[],
    };

    manager.swap_model(&whisper);
    // Keep transcribing with the old model while the new one loads.
    let mut served_during_load = 0;
    let loaded = loop {
        if let Ok(event) = events.try_recv() {
            match event {
                BridgeEvent::ModelLoaded { name, .. } => break name,
                BridgeEvent::ModelLoadFailed { message, .. } => panic!("{message}"),
                _ => continue,
            }
        }
        let model = slot.get();
        let text = model.transcribe(&speech, &options).unwrap();
        println!("served by {} during load: {text:?}", model.model_name());
        served_during_load += 1;
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(loaded, "kb-whisper-small-q5_0");
    assert!(served_during_load > 0);

    let model = slot.get();
    let t = Instant::now();
    let text = model.transcribe(&speech, &options).unwrap();
    println!(
        "after swap {} (auto language) in {} ms: {text:?}",
        model.model_name(),
        t.elapsed().as_millis()
    );
    assert_eq!(model.model_name(), "kb-whisper-small-q5_0");
    assert!(text.to_lowercase().contains("svensk"), "{text}");
    assert_eq!(store.current().model_path, whisper);

    // A non-model file keeps Whisper serving.
    let bogus = dir.path().join("notes.bin");
    std::fs::write(&bogus, b"not a model").unwrap();
    manager.swap_model(&bogus);
    let failure = loop {
        match tokio::time::timeout(Duration::from_secs(30), events.recv()).await {
            Ok(Some(BridgeEvent::ModelLoadFailed { message, .. })) => break message,
            Ok(Some(_)) => continue,
            other => panic!("expected ModelLoadFailed, got {other:?}"),
        }
    };
    println!("bogus model rejected: {failure}");
    assert_eq!(slot.get().model_name(), "kb-whisper-small-q5_0");
    assert_eq!(store.current().model_path, whisper);
}
