use ptt_bridge::model::{list_models, models_next_to, ModelLoader, ModelManager, TranscriberSlot};
use ptt_bridge::settings::{Setting, SettingsStore};
use ptt_bridge::status::{BridgeEvent, EventSink};
use ptt_bridge::transcriber::{TranscribeError, TranscribeOptions, Transcriber};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::sync::{mpsc, Notify};

struct Named {
    name: String,
    vocabulary: bool,
}

impl Transcriber for Named {
    fn model_name(&self) -> &str {
        &self.name
    }

    fn supports_vocabulary(&self) -> bool {
        self.vocabulary
    }

    fn transcribe(&self, _: &[f32], _: &TranscribeOptions) -> Result<String, TranscribeError> {
        Ok(self.name.clone())
    }
}

fn named(name: &str) -> Arc<dyn Transcriber> {
    Arc::new(Named {
        name: name.into(),
        vocabulary: false,
    })
}

fn stem(path: &Path) -> String {
    path.file_stem().unwrap().to_string_lossy().into_owned()
}

/// Loads any `*.gguf`/`*.bin` path whose stem does not start with "broken".
/// `gate`, when set, blocks every load until notified.
fn fake_loader(gate: Option<Arc<Notify>>, loads: Arc<Mutex<Vec<String>>>) -> ModelLoader {
    let rt = tokio::runtime::Handle::current();
    Arc::new(move |path: &Path| {
        loads.lock().unwrap().push(stem(path));
        if let Some(gate) = &gate {
            rt.block_on(gate.notified());
        }
        if stem(path).starts_with("broken") {
            Err(TranscribeError::Load {
                path: path.display().to_string(),
                message: "not a model".into(),
            })
        } else {
            Ok(Arc::new(Named {
                name: stem(path),
                vocabulary: stem(path).contains("vocab"),
            }) as Arc<dyn Transcriber>)
        }
    })
}

struct Fixture {
    _dir: tempfile::TempDir,
    models: PathBuf,
    config_path: PathBuf,
    store: Arc<SettingsStore>,
    events: mpsc::UnboundedReceiver<BridgeEvent>,
}

fn fixture() -> Fixture {
    let dir = tempfile::tempdir().unwrap();
    let models = dir.path().join("models");
    std::fs::create_dir(&models).unwrap();
    let config_path = dir.path().join("config.toml");
    std::fs::write(
        &config_path,
        format!(
            "auth_token = \"tok\"\nmodel_path = \"{}\"\n",
            models.join("pianissimo.gguf").display()
        ),
    )
    .unwrap();
    let (store, _) = SettingsStore::load_or_create(&config_path).unwrap();
    let (_tx, events) = mpsc::unbounded_channel();
    Fixture {
        _dir: dir,
        models,
        config_path,
        store: Arc::new(store),
        events,
    }
}

fn start(f: &mut Fixture, loader: ModelLoader) -> ModelManager {
    let (tx, rx) = mpsc::unbounded_channel();
    f.events = rx;
    ModelManager::start(
        named("pianissimo"),
        f.models.join("pianissimo.gguf"),
        Arc::clone(&f.store),
        loader,
        EventSink::new(tx),
    )
}

async fn next_event(rx: &mut mpsc::UnboundedReceiver<BridgeEvent>) -> BridgeEvent {
    tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("event within 2 s")
        .expect("event channel open")
}

fn loaded(path: PathBuf, vocabulary_supported: bool) -> BridgeEvent {
    BridgeEvent::ModelLoaded {
        name: stem(&path),
        path,
        vocabulary_supported,
        languages: None,
    }
}

fn loading(path: PathBuf) -> BridgeEvent {
    BridgeEvent::ModelLoading {
        name: stem(&path),
        path,
    }
}

#[test]
fn list_models_returns_sorted_gguf_and_bin_files_marking_the_active_one() {
    let dir = tempfile::tempdir().unwrap();
    for name in [
        "pianissimo-sv-Q8_0.gguf",
        "kb-whisper-small-q5_0.bin",
        "notes.txt",
        ".DS_Store",
        "Big.GGUF",
    ] {
        std::fs::write(dir.path().join(name), b"x").unwrap();
    }
    std::fs::create_dir(dir.path().join("folder.bin")).unwrap();
    let active = dir.path().join("pianissimo-sv-Q8_0.gguf");

    let models = list_models(dir.path(), &active).unwrap();
    let summary: Vec<(String, bool)> = models.iter().map(|m| (m.name.clone(), m.active)).collect();
    assert_eq!(
        summary,
        vec![
            ("Big".to_string(), false),
            ("kb-whisper-small-q5_0".to_string(), false),
            ("pianissimo-sv-Q8_0".to_string(), true),
        ]
    );
    assert_eq!(models[1].path, dir.path().join("kb-whisper-small-q5_0.bin"));
}

#[test]
fn slot_hands_out_the_current_transcriber() {
    let slot = TranscriberSlot::new(named("a"));
    let held = slot.get();
    slot.set(named("b"));
    assert_eq!(held.model_name(), "a", "a running session keeps its model");
    assert_eq!(slot.get().model_name(), "b");
}

#[tokio::test]
async fn swap_loads_in_background_then_switches_persists_and_announces() {
    let mut f = fixture();
    let gate = Arc::new(Notify::new());
    let loads = Arc::new(Mutex::new(Vec::new()));
    let manager = start(
        &mut f,
        fake_loader(Some(Arc::clone(&gate)), Arc::clone(&loads)),
    );
    let slot = manager.slot();
    let whisper = f.models.join("kb-whisper-vocab.bin");

    manager.swap_model(&whisper);
    assert_eq!(
        next_event(&mut f.events).await,
        loading(f.models.join("kb-whisper-vocab.bin"))
    );
    assert_eq!(
        slot.get().model_name(),
        "pianissimo",
        "the old model keeps serving while the new one loads"
    );

    gate.notify_one();
    assert_eq!(
        next_event(&mut f.events).await,
        loaded(f.models.join("kb-whisper-vocab.bin"), true)
    );
    assert_eq!(slot.get().model_name(), "kb-whisper-vocab");
    assert_eq!(manager.active_path(), whisper);
    assert_eq!(f.store.current().model_path, whisper);
    let raw = std::fs::read_to_string(&f.config_path).unwrap();
    assert!(raw.contains("kb-whisper-vocab.bin"), "{raw}");
    assert_eq!(*loads.lock().unwrap(), vec!["kb-whisper-vocab"]);
}

#[tokio::test]
async fn failed_load_keeps_the_old_model_and_does_not_persist() {
    let mut f = fixture();
    let loads = Arc::new(Mutex::new(Vec::new()));
    let manager = start(&mut f, fake_loader(None, loads));
    let broken = f.models.join("broken.bin");

    manager.swap_model(&broken);
    assert_eq!(
        next_event(&mut f.events).await,
        loading(f.models.join("broken.bin"))
    );
    match next_event(&mut f.events).await {
        BridgeEvent::ModelLoadFailed {
            name,
            path,
            message,
        } => {
            assert_eq!(name, "broken");
            assert_eq!(path, broken);
            assert!(message.contains("not a model"), "{message}");
        }
        other => panic!("expected ModelLoadFailed, got {other:?}"),
    }
    assert_eq!(manager.slot().get().model_name(), "pianissimo");
    assert_eq!(manager.active_path(), f.models.join("pianissimo.gguf"));
    assert_eq!(
        f.store.current().model_path,
        f.models.join("pianissimo.gguf")
    );
}

#[tokio::test]
async fn newer_request_supersedes_a_pending_load() {
    let mut f = fixture();
    let gate = Arc::new(Notify::new());
    let loads = Arc::new(Mutex::new(Vec::new()));
    let manager = start(
        &mut f,
        fake_loader(Some(Arc::clone(&gate)), Arc::clone(&loads)),
    );

    manager.swap_model(f.models.join("first.bin"));
    assert_eq!(
        next_event(&mut f.events).await,
        loading(f.models.join("first.bin"))
    );
    manager.swap_model(f.models.join("second.bin"));
    manager.swap_model(f.models.join("third.bin"));
    gate.notify_one(); // finish "first"; its result is discarded

    assert_eq!(
        next_event(&mut f.events).await,
        loading(f.models.join("third.bin"))
    );
    gate.notify_one();
    assert_eq!(
        next_event(&mut f.events).await,
        loaded(f.models.join("third.bin"), false)
    );
    assert_eq!(manager.slot().get().model_name(), "third");
    assert_eq!(
        *loads.lock().unwrap(),
        vec!["first", "third"],
        "only one load at a time; the newest request wins"
    );
}

#[tokio::test]
async fn swapping_back_to_the_active_model_cancels_a_pending_swap() {
    let mut f = fixture();
    let gate = Arc::new(Notify::new());
    let loads = Arc::new(Mutex::new(Vec::new()));
    let manager = start(
        &mut f,
        fake_loader(Some(Arc::clone(&gate)), Arc::clone(&loads)),
    );

    manager.swap_model(f.models.join("other.bin"));
    assert_eq!(
        next_event(&mut f.events).await,
        loading(f.models.join("other.bin"))
    );
    manager.swap_model(f.models.join("pianissimo.gguf"));
    gate.notify_one();

    assert_eq!(
        next_event(&mut f.events).await,
        loaded(f.models.join("pianissimo.gguf"), false)
    );
    assert_eq!(manager.slot().get().model_name(), "pianissimo");
    assert_eq!(*loads.lock().unwrap(), vec!["other"]);
}

#[tokio::test]
async fn external_model_path_edit_triggers_the_same_hot_swap() {
    let mut f = fixture();
    let loads = Arc::new(Mutex::new(Vec::new()));
    let manager = start(&mut f, fake_loader(None, Arc::clone(&loads)));

    let whisper = f.models.join("kb-whisper-small.bin");
    f.store.update(Setting::ModelPath(whisper.clone())).unwrap();
    assert_eq!(
        next_event(&mut f.events).await,
        loading(f.models.join("kb-whisper-small.bin"))
    );
    assert_eq!(
        next_event(&mut f.events).await,
        loaded(f.models.join("kb-whisper-small.bin"), false)
    );
    assert_eq!(manager.active_path(), whisper);

    // Unrelated edits do not reload; a failed path is not retried on every edit.
    f.store
        .update(Setting::ModelPath(f.models.join("broken.bin")))
        .unwrap();
    assert_eq!(
        next_event(&mut f.events).await,
        loading(f.models.join("broken.bin"))
    );
    assert!(matches!(
        next_event(&mut f.events).await,
        BridgeEvent::ModelLoadFailed { .. }
    ));
    f.store.update(Setting::TrailingSpace(true)).unwrap();
    tokio::time::sleep(Duration::from_millis(100)).await;
    assert!(f.events.try_recv().is_err());
    assert_eq!(*loads.lock().unwrap(), vec!["kb-whisper-small", "broken"]);
    assert_eq!(manager.slot().get().model_name(), "kb-whisper-small");
}

#[test]
fn models_next_to_lists_the_folder_of_the_active_model() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("pianissimo.gguf"), b"x").unwrap();
    std::fs::write(dir.path().join("kb-whisper-small.bin"), b"x").unwrap();
    let models = models_next_to(&dir.path().join("pianissimo.gguf")).unwrap();
    assert_eq!(models.len(), 2);
    assert!(models.iter().any(|m| m.name == "pianissimo" && m.active));
}

#[tokio::test]
async fn first_model_can_be_chosen_after_the_configured_one_fails() {
    let f = fixture();
    let missing = f.models.join("broken.gguf");
    f.store.update(Setting::ModelPath(missing.clone())).unwrap();
    let (tx, mut events) = mpsc::unbounded_channel();
    let loader = fake_loader(None, Arc::default());
    let load = |path: &Path| {
        ModelManager::load(
            path.to_path_buf(),
            Arc::clone(&f.store),
            Arc::clone(&loader),
            EventSink::new(tx.clone()),
        )
    };

    assert!(load(&missing).await.is_err());
    assert_eq!(next_event(&mut events).await, loading(missing.clone()));

    // Another file that fails to load is not saved.
    assert!(load(&f.models.join("broken-too.gguf")).await.is_err());
    next_event(&mut events).await;
    assert_eq!(f.store.current().model_path, missing);

    let chosen = f.models.join("kb-whisper-small.bin");
    let manager = load(&chosen).await.unwrap();
    assert_eq!(next_event(&mut events).await, loading(chosen.clone()));
    assert_eq!(next_event(&mut events).await, loaded(chosen.clone(), false));
    assert_eq!(manager.active_path(), chosen);
    let saved = std::fs::read_to_string(&f.config_path).unwrap();
    assert!(saved.contains("kb-whisper-small.bin"), "{saved}");
}
