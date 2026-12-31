use futures_util::{SinkExt, StreamExt};
use ptt_bridge::config::{Config, InputGain};
use ptt_bridge::model::TranscriberSlot;
use ptt_bridge::paster::{PasteError, Paster};
use ptt_bridge::protocol::EmptyReason;
use ptt_bridge::settings::{Setting, SettingsStore};
use ptt_bridge::status::{BridgeEvent, SessionOutcome};
use ptt_bridge::transcriber::{LanguageSupport, TranscribeError, TranscribeOptions, Transcriber};
use ptt_bridge::ws::Bridge;
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tokio::net::TcpStream;
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

type HandsetWs = WebSocketStream<MaybeTlsStream<TcpStream>>;

struct FakePaster {
    pasted: Arc<Mutex<Vec<String>>>,
    events: Arc<Mutex<Vec<String>>>,
    delay: Duration,
    in_flight: Arc<AtomicBool>,
    overlap_detected: Arc<AtomicBool>,
    fail_with: Option<String>,
}

impl FakePaster {
    fn new() -> (Self, Arc<Mutex<Vec<String>>>) {
        let pasted = Arc::new(Mutex::new(Vec::new()));
        let events = Arc::new(Mutex::new(Vec::new()));
        let paster = Self {
            pasted: Arc::clone(&pasted),
            events,
            delay: Duration::ZERO,
            in_flight: Arc::new(AtomicBool::new(false)),
            overlap_detected: Arc::new(AtomicBool::new(false)),
            fail_with: None,
        };
        (paster, pasted)
    }

    fn with_delay(delay: Duration) -> (Self, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
        let (mut paster, pasted) = Self::new();
        paster.delay = delay;
        let overlap = Arc::clone(&paster.overlap_detected);
        (paster, pasted, overlap)
    }

    fn with_events(delay: Duration) -> (Self, Arc<Mutex<Vec<String>>>, Arc<AtomicBool>) {
        let (mut paster, _) = Self::new();
        paster.delay = delay;
        let events = Arc::clone(&paster.events);
        let overlap = Arc::clone(&paster.overlap_detected);
        (paster, events, overlap)
    }

    fn failing(msg: &str) -> Self {
        let (mut paster, _) = Self::new();
        paster.fail_with = Some(msg.into());
        paster
    }
}

impl Paster for FakePaster {
    fn paste(&self, text: &str) -> Result<(), PasteError> {
        if self.in_flight.swap(true, Ordering::SeqCst) {
            self.overlap_detected.store(true, Ordering::SeqCst);
        }
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        let res = if let Some(msg) = &self.fail_with {
            Err(PasteError::Failed(msg.clone()))
        } else {
            self.pasted.lock().unwrap().push(text.to_string());
            self.events.lock().unwrap().push(format!("paste:{text}"));
            Ok(())
        };
        self.in_flight.store(false, Ordering::SeqCst);
        res
    }

    fn send_enter(&self) -> Result<(), PasteError> {
        if self.in_flight.swap(true, Ordering::SeqCst) {
            self.overlap_detected.store(true, Ordering::SeqCst);
        }
        let res = if let Some(msg) = &self.fail_with {
            Err(PasteError::Failed(msg.clone()))
        } else {
            self.events.lock().unwrap().push("enter".to_string());
            Ok(())
        };
        self.in_flight.store(false, Ordering::SeqCst);
        res
    }
}

struct FakeTranscriber {
    model_name: String,
    responses: Arc<Mutex<VecDeque<Result<String, String>>>>,
    default_response: String,
    delay: Duration,
    received_lengths: Arc<Mutex<Vec<usize>>>,
    received_languages: Arc<Mutex<Vec<Option<String>>>>,
    received_peaks: Arc<Mutex<Vec<f32>>>,
    received_vocabularies: Arc<Mutex<Vec<Vec<String>>>>,
    vocabulary: bool,
    languages: Option<LanguageSupport>,
}

impl FakeTranscriber {
    fn new(model_name: &str, response: &str) -> (Self, Arc<Mutex<Vec<usize>>>) {
        Self::with_responses(model_name, vec![], response, Duration::ZERO)
    }

    fn with_responses(
        model_name: &str,
        responses: Vec<&str>,
        default_response: &str,
        delay: Duration,
    ) -> (Self, Arc<Mutex<Vec<usize>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                model_name: model_name.into(),
                responses: Arc::new(Mutex::new(
                    responses.into_iter().map(|s| Ok(s.to_string())).collect(),
                )),
                default_response: default_response.into(),
                delay,
                received_lengths: Arc::clone(&log),
                received_languages: Arc::new(Mutex::new(Vec::new())),
                received_peaks: Arc::new(Mutex::new(Vec::new())),
                received_vocabularies: Arc::new(Mutex::new(Vec::new())),
                vocabulary: false,
                languages: None,
            },
            log,
        )
    }

    fn failing(model_name: &str, err: &str) -> Self {
        Self {
            model_name: model_name.into(),
            responses: Arc::new(Mutex::new(VecDeque::from([Err(err.to_string())]))),
            default_response: String::new(),
            delay: Duration::ZERO,
            received_lengths: Arc::new(Mutex::new(Vec::new())),
            received_languages: Arc::new(Mutex::new(Vec::new())),
            received_peaks: Arc::new(Mutex::new(Vec::new())),
            received_vocabularies: Arc::new(Mutex::new(Vec::new())),
            vocabulary: false,
            languages: None,
        }
    }
}

impl Transcriber for FakeTranscriber {
    fn model_name(&self) -> &str {
        &self.model_name
    }

    fn supports_vocabulary(&self) -> bool {
        self.vocabulary
    }

    fn language_support(&self) -> Option<&LanguageSupport> {
        self.languages.as_ref()
    }

    fn transcribe(
        &self,
        pcm_f32: &[f32],
        options: &TranscribeOptions,
    ) -> Result<String, TranscribeError> {
        let language = options.language;
        self.received_vocabularies
            .lock()
            .unwrap()
            .push(options.vocabulary.to_vec());
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        self.received_lengths.lock().unwrap().push(pcm_f32.len());
        self.received_peaks
            .lock()
            .unwrap()
            .push(pcm_f32.iter().fold(0.0f32, |m, s| m.max(s.abs())));
        self.received_languages
            .lock()
            .unwrap()
            .push(language.map(str::to_string));
        match self.responses.lock().unwrap().pop_front() {
            Some(Ok(text)) => Ok(text),
            Some(Err(msg)) => Err(TranscribeError::Inference(msg)),
            None => Ok(self.default_response.clone()),
        }
    }
}

fn synth_sine_pcm_i16(num_samples: usize, amplitude: i16) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(num_samples * 2);
    for i in 0..num_samples {
        let t = i as f32 / 16_000.0;
        let sample = ((2.0 * std::f32::consts::PI * 440.0 * t).sin() * amplitude as f32) as i16;
        bytes.extend_from_slice(&sample.to_le_bytes());
    }
    bytes
}

fn test_config() -> Config {
    Config::from_toml_str(
        r#"
bind_addr = "127.0.0.1"
port = 0
auth_token = "top-secret"
"#,
    )
    .expect("valid test config")
}

async fn connect_raw(addr: SocketAddr, token: Option<&str>) -> Result<HandsetWs, WsError> {
    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    if let Some(tok) = token {
        req.headers_mut()
            .insert("Authorization", format!("Bearer {tok}").parse().unwrap());
    }
    let (ws, _) = tokio_tungstenite::connect_async(req).await?;
    Ok(ws)
}

async fn recv_json(ws: &mut HandsetWs) -> serde_json::Value {
    let msg = ws.next().await.expect("ws frame").expect("valid ws msg");
    let Message::Text(txt) = msg else {
        panic!("expected JSON text frame, got {msg:?}");
    };
    serde_json::from_str(&txt).expect("valid json")
}

async fn connect_handset(addr: SocketAddr) -> (HandsetWs, serde_json::Value) {
    let mut ws = connect_raw(addr, Some("top-secret"))
        .await
        .expect("authenticated handset connect");
    let hello = recv_json(&mut ws).await;
    (ws, hello)
}

async fn stream_dictation_session(ws: &mut HandsetWs, session_id: u64, pcm: &[u8]) {
    ws.send(Message::Text(
        format!(
            r#"{{"type":"start","session_id":{session_id},"sample_rate":16000,"battery_pct":84}}"#
        )
        .into(),
    ))
    .await
    .unwrap();
    for chunk in pcm.chunks(1280) {
        ws.send(Message::Binary(chunk.to_vec().into()))
            .await
            .unwrap();
    }
    ws.send(Message::Text(
        format!(r#"{{"type":"stop","session_id":{session_id}}}"#).into(),
    ))
    .await
    .unwrap();
}

#[tokio::test]
async fn rejects_missing_or_wrong_bearer_token_with_401_and_greets_valid_handset() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej världen.");
    let (paster, _) = FakePaster::new();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    match connect_raw(addr, None).await.expect_err("missing token") {
        WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
        other => panic!("expected HTTP 401, got {other:?}"),
    }

    match connect_raw(addr, Some("wrong-token"))
        .await
        .expect_err("wrong token")
    {
        WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
        other => panic!("expected HTTP 401, got {other:?}"),
    }

    let (_ws, hello) = connect_handset(addr).await;
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["v"], 1);
    assert_eq!(hello["model"], "fake-pianissimo");
    assert_eq!(hello["ready"], true);

    handle.shutdown().await;
}

#[tokio::test]
async fn replay_after_lost_reply_pastes_only_once_and_distinguishes_reboots() {
    let (fake, seen) = FakeTranscriber::new("fake", "Hej.");
    let (paster, pasted, _) = FakePaster::with_delay(Duration::from_millis(100));
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .unwrap();
    let addr = bridge.local_addr();
    let handle = bridge.spawn();
    let pcm = synth_sine_pcm_i16(8_000, 8_000);
    let mut replies = Vec::new();
    let mut ids = Vec::new();
    for boot_id in [123, 123, 123, 456] {
        let (mut ws, hello) = connect_handset(addr).await;
        ids.push(hello["bridge_id"].clone());
        ws.send(Message::Text(
            r#"{"type":"start","session_id":1,"sample_rate":16000}"#.into(),
        ))
        .await
        .unwrap();
        ws.send(Message::Binary(pcm.clone().into())).await.unwrap();
        ws.send(Message::Text(
            format!(r#"{{"type":"stop","session_id":1,"boot_id":{boot_id}}}"#).into(),
        ))
        .await
        .unwrap();
        if ids.len() == 1 {
            // Lose the first connection after the worker has accepted the audio.
            tokio::time::timeout(Duration::from_secs(2), async {
                while seen.lock().unwrap().is_empty() {
                    tokio::task::yield_now().await;
                }
            })
            .await
            .unwrap();
            drop(ws);
        } else {
            replies.push(recv_json(&mut ws).await);
        }
    }
    assert_eq!(*seen.lock().unwrap(), vec![8_000, 8_000]);
    assert_eq!(*pasted.lock().unwrap(), vec!["Hej.", "Hej."]);
    assert_eq!(replies[0]["type"], "result");
    assert_eq!(replies[0], replies[1]);
    assert!(ids[0].is_u64() && ids.iter().all(|id| id == &ids[0]));
    handle.shutdown().await;
}

#[tokio::test]
async fn transcribes_valid_dictation_session_and_returns_result_with_latency() {
    let (fake, seen) = FakeTranscriber::new("fake-pianissimo", "Hej världen.");
    let (paster, pasted) = FakePaster::new();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _hello) = connect_handset(addr).await;
    let pcm = synth_sine_pcm_i16(8_000, 8_000);
    stream_dictation_session(&mut ws, 7, &pcm).await;

    let reply = recv_json(&mut ws).await;
    assert_eq!(reply["type"], "result");
    assert_eq!(reply["session_id"], 7);
    assert_eq!(reply["text"], "Hej världen.");
    assert!(reply["latency_ms"].is_u64());
    assert_eq!(*seen.lock().unwrap(), vec![8_000]);
    assert_eq!(*pasted.lock().unwrap(), vec!["Hej världen."]);

    handle.shutdown().await;
}

#[tokio::test]
async fn new_authenticated_handset_replaces_existing_connection_but_unauthorized_does_not() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Andra enheten.");
    let (paster, _) = FakePaster::new();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws1, _) = connect_handset(addr).await;
    assert!(connect_raw(addr, Some("bad-token")).await.is_err());

    let (mut ws2, _) = connect_handset(addr).await;

    let closed = tokio::time::timeout(Duration::from_millis(500), async {
        loop {
            match ws1.next().await {
                None | Some(Ok(Message::Close(_))) | Some(Err(_)) => break true,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await
    .expect("old handset connection must be closed promptly");
    assert!(closed);

    stream_dictation_session(&mut ws2, 1, &synth_sine_pcm_i16(6_000, 8_000)).await;
    let reply = recv_json(&mut ws2).await;
    assert_eq!(reply["type"], "result");
    assert_eq!(reply["text"], "Andra enheten.");

    handle.shutdown().await;
}

#[tokio::test]
async fn filters_too_short_silent_blank_cancelled_and_preserves_session_on_stale_stop() {
    let (fake, seen) = FakeTranscriber::with_responses(
        "fake-pianissimo",
        vec!["   \n  ", "Fungerar!"],
        "",
        Duration::ZERO,
    );
    let (paster, pasted) = FakePaster::new();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _) = connect_handset(addr).await;

    // 1. Too short (100 ms < 250 ms)
    stream_dictation_session(&mut ws, 10, &synth_sine_pcm_i16(1_600, 8_000)).await;
    let v10 = recv_json(&mut ws).await;
    assert_eq!(v10["type"], "empty");
    assert_eq!(v10["session_id"], 10);
    assert_eq!(v10["reason"], "too_short");

    // 2. Silence (500 ms zeros)
    stream_dictation_session(&mut ws, 11, &vec![0u8; 8_000 * 2]).await;
    let v11 = recv_json(&mut ws).await;
    assert_eq!(v11["type"], "empty");
    assert_eq!(v11["session_id"], 11);
    assert_eq!(v11["reason"], "silence");

    // 3. Cancelled session -> must NOT call transcriber
    ws.send(Message::Text(
        r#"{"type":"start","session_id":12,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(synth_sine_pcm_i16(8_000, 8_000).into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"cancel","session_id":12}"#.into()))
        .await
        .unwrap();

    // 4. Blank transcript from model
    stream_dictation_session(&mut ws, 13, &synth_sine_pcm_i16(8_000, 8_000)).await;
    let v13 = recv_json(&mut ws).await;
    assert_eq!(v13["type"], "empty");
    assert_eq!(v13["session_id"], 13);
    assert_eq!(v13["reason"], "blank");

    // 5. Stale/mismatched stop during session 14 must return session_mismatch WITHOUT dropping session 14
    ws.send(Message::Text(
        r#"{"type":"start","session_id":14,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(synth_sine_pcm_i16(8_000, 8_000).into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"stop","session_id":999}"#.into()))
        .await
        .unwrap();
    let mismatch = recv_json(&mut ws).await;
    assert_eq!(mismatch["type"], "error");
    assert_eq!(mismatch["code"], "session_mismatch");

    ws.send(Message::Text(r#"{"type":"stop","session_id":14}"#.into()))
        .await
        .unwrap();
    let v14 = recv_json(&mut ws).await;
    assert_eq!(v14["type"], "result");
    assert_eq!(v14["session_id"], 14);
    assert_eq!(v14["text"], "Fungerar!");

    assert_eq!(*seen.lock().unwrap(), vec![8_000, 8_000]);
    assert_eq!(*pasted.lock().unwrap(), vec!["Fungerar!"]);

    handle.shutdown().await;
}

#[tokio::test]
async fn default_limit_keeps_two_minutes_and_discards_an_extra_frame() {
    let (fake, seen) = FakeTranscriber::new("fake", "Klar.");
    let peaks = Arc::clone(&fake.received_peaks);
    let (paster, _) = FakePaster::new();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .unwrap();
    let addr = bridge.local_addr();
    let handle = bridge.spawn();
    let (mut ws, _) = connect_handset(addr).await;
    let samples = 120 * 16_000;
    let mut pcm = synth_sine_pcm_i16(samples, 8_000);
    assert_eq!(pcm.len(), 3_840_000);
    pcm.extend_from_slice(&[0x7f; 1280]); // one extra 40 ms WebSocket frame
    stream_dictation_session(&mut ws, 1, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");
    assert_eq!(*seen.lock().unwrap(), vec![samples]);
    // The nearly full-scale marker must not displace any of the original audio.
    assert!(peaks.lock().unwrap()[0] < 0.5);
    handle.shutdown().await;
}

#[tokio::test]
async fn enforces_max_duration_cap_serializes_sessions_and_replies_to_idle_ping() {
    let mut cfg = test_config();
    cfg.max_duration_s = 1;
    cfg.trailing_space = true;
    let (fake, seen) = FakeTranscriber::with_responses(
        "fake-pianissimo",
        vec!["Första.", "Andra."],
        "",
        Duration::from_millis(20),
    );
    let (paster, pasted, overlap) = FakePaster::with_delay(Duration::from_millis(30));
    let bridge = Bridge::bind(cfg, Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _) = connect_handset(addr).await;

    ws.send(Message::Ping(b"hb".to_vec().into())).await.unwrap();
    let pong = tokio::time::timeout(Duration::from_millis(500), ws.next())
        .await
        .expect("pong must arrive promptly while idle")
        .unwrap()
        .unwrap();
    assert_eq!(pong, Message::Pong(b"hb".to_vec().into()));

    stream_dictation_session(&mut ws, 20, &synth_sine_pcm_i16(24_000, 8_000)).await;
    stream_dictation_session(&mut ws, 21, &synth_sine_pcm_i16(6_000, 8_000)).await;

    let v20 = recv_json(&mut ws).await;
    let v21 = recv_json(&mut ws).await;
    assert_eq!(v20["session_id"], 20);
    assert_eq!(v20["text"], "Första.");
    assert_eq!(v21["session_id"], 21);
    assert_eq!(v21["text"], "Andra.");
    assert_eq!(*seen.lock().unwrap(), vec![16_000, 6_000]);
    assert_eq!(*pasted.lock().unwrap(), vec!["Första. ", "Andra. "]);
    assert!(!overlap.load(Ordering::SeqCst), "pastes must never overlap");

    handle.shutdown().await;
}

#[tokio::test]
async fn reports_paste_failed_error_when_paster_errors() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    let bridge = Bridge::bind(
        test_config(),
        Arc::new(fake),
        Arc::new(FakePaster::failing("accessibility denied")),
    )
    .await
    .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _) = connect_handset(addr).await;
    stream_dictation_session(&mut ws, 30, &synth_sine_pcm_i16(8_000, 8_000)).await;
    let reply = recv_json(&mut ws).await;
    assert_eq!(reply["type"], "error");
    assert_eq!(reply["session_id"], 30);
    assert_eq!(reply["code"], "paste_failed");

    handle.shutdown().await;
}

#[tokio::test]
async fn transcribe_error_leaves_paster_untouched() {
    let fake = FakeTranscriber::failing("fake-pianissimo", "metal failure");
    let (paster, pasted) = FakePaster::new();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _) = connect_handset(addr).await;
    stream_dictation_session(&mut ws, 31, &synth_sine_pcm_i16(8_000, 8_000)).await;
    let reply = recv_json(&mut ws).await;
    assert_eq!(reply["type"], "error");
    assert_eq!(reply["session_id"], 31);
    assert_eq!(reply["code"], "transcribe_failed");
    assert!(pasted.lock().unwrap().is_empty());

    handle.shutdown().await;
}

#[tokio::test]
async fn enter_message_is_serialized_after_pending_dictation_paste() {
    let (fake, _) = FakeTranscriber::with_responses(
        "fake-pianissimo",
        vec!["Skicka detta."],
        "",
        Duration::from_millis(30),
    );
    let (paster, events, overlap) = FakePaster::with_events(Duration::from_millis(30));
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _) = connect_handset(addr).await;

    // Stream a Dictation Session and immediately follow with Enter before paste completes.
    stream_dictation_session(&mut ws, 40, &synth_sine_pcm_i16(8_000, 8_000)).await;
    ws.send(Message::Text(r#"{"type":"enter"}"#.into()))
        .await
        .unwrap();

    let reply = recv_json(&mut ws).await;
    assert_eq!(reply["type"], "result");
    assert_eq!(reply["session_id"], 40);

    // Give the serialized worker a moment to finish the queued Enter job.
    tokio::time::sleep(Duration::from_millis(80)).await;
    assert_eq!(
        *events.lock().unwrap(),
        vec!["paste:Skicka detta.", "enter"]
    );
    assert!(
        !overlap.load(Ordering::SeqCst),
        "paste and enter must not overlap"
    );

    handle.shutdown().await;
}

#[tokio::test]
async fn enter_message_reports_paste_failed_when_paster_errors() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    let bridge = Bridge::bind(
        test_config(),
        Arc::new(fake),
        Arc::new(FakePaster::failing("accessibility denied")),
    )
    .await
    .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _) = connect_handset(addr).await;
    ws.send(Message::Text(r#"{"type":"enter"}"#.into()))
        .await
        .unwrap();

    let reply = recv_json(&mut ws).await;
    assert_eq!(reply["type"], "error");
    assert!(reply.get("session_id").is_none());
    assert_eq!(reply["code"], "paste_failed");

    handle.shutdown().await;
}

#[tokio::test]
async fn worker_reads_live_settings_per_dictation_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "bind_addr = \"127.0.0.1\"\nport = 0\nauth_token = \"top-secret\"\n",
    )
    .unwrap();
    let (store, _) = SettingsStore::load_or_create(&path).unwrap();

    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    let languages = Arc::clone(&fake.received_languages);
    let (paster, pasted) = FakePaster::new();
    let bridge = Bridge::bind(store.live(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();
    let (mut ws, _hello) = connect_handset(addr).await;
    let pcm = synth_sine_pcm_i16(8_000, 8_000);

    stream_dictation_session(&mut ws, 1, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    store.update(Setting::TrailingSpace(true)).unwrap();
    stream_dictation_session(&mut ws, 2, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    store.update(Setting::Language("auto".into())).unwrap();
    stream_dictation_session(&mut ws, 3, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    store.update(Setting::MinRms(0.9)).unwrap();
    stream_dictation_session(&mut ws, 4, &pcm).await;
    let reply = recv_json(&mut ws).await;
    assert_eq!(reply["type"], "empty");
    assert_eq!(reply["reason"], "silence");

    assert_eq!(*pasted.lock().unwrap(), vec!["Hej.", "Hej. ", "Hej. "]);
    assert_eq!(
        *languages.lock().unwrap(),
        vec![Some("sv".to_string()), Some("sv".to_string()), None],
        "language is read per Dictation Session; \"auto\" means autodetect"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn input_gain_amplifies_after_the_silence_gate_per_dictation_session() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "bind_addr = \"127.0.0.1\"\nport = 0\nauth_token = \"top-secret\"\n",
    )
    .unwrap();
    let (store, _) = SettingsStore::load_or_create(&path).unwrap();

    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    let peaks = Arc::clone(&fake.received_peaks);
    let (paster, _) = FakePaster::new();
    let bridge = Bridge::bind(store.live(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();
    let (mut ws, _hello) = connect_handset(addr).await;
    // Peak 0.1 (RMS ≈ 0.07) passes the default Silence Gate (0.04).
    let speech = synth_sine_pcm_i16(8_000, 3_277);
    // Peak 0.03 (RMS ≈ 0.02) is below it, however much gain is configured.
    let quiet = synth_sine_pcm_i16(8_000, 983);

    stream_dictation_session(&mut ws, 1, &speech).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    store
        .update(Setting::InputGain(InputGain::Plus6Db))
        .unwrap();
    stream_dictation_session(&mut ws, 2, &speech).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    store
        .update(Setting::InputGain(InputGain::Plus18Db))
        .unwrap();
    stream_dictation_session(&mut ws, 3, &quiet).await;
    let reply = recv_json(&mut ws).await;
    assert_eq!(reply["type"], "empty");
    assert_eq!(
        reply["reason"], "silence",
        "the Silence Gate measures the unamplified clip"
    );

    store.update(Setting::InputGain(InputGain::Auto)).unwrap();
    stream_dictation_session(&mut ws, 4, &speech).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    let peaks = peaks.lock().unwrap().clone();
    assert_eq!(peaks.len(), 3, "{peaks:?}");
    assert!((peaks[0] - 0.1).abs() < 0.001, "off: {peaks:?}");
    assert!((peaks[1] - 0.2).abs() < 0.002, "+6 dB: {peaks:?}");
    assert!((peaks[2] - 0.891).abs() < 0.002, "auto: {peaks:?}");
    handle.shutdown().await;
}

#[tokio::test]
async fn vocabulary_is_passed_only_to_models_that_support_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "bind_addr = \"127.0.0.1\"\nport = 0\nauth_token = \"top-secret\"\n",
    )
    .unwrap();
    let (store, _) = SettingsStore::load_or_create(&path).unwrap();

    let (mut parakeet, _) = FakeTranscriber::new("fake-parakeet", "Hej.");
    parakeet.vocabulary = true;
    let parakeet_vocab = Arc::clone(&parakeet.received_vocabularies);
    let (whisper, _) = FakeTranscriber::new("fake-whisper", "Hej.");
    let whisper_vocab = Arc::clone(&whisper.received_vocabularies);
    let whisper_languages = Arc::clone(&whisper.received_languages);

    let slot = TranscriberSlot::from(Arc::new(parakeet));
    let (paster, _) = FakePaster::new();
    let bridge = Bridge::bind(store.live(), slot.clone(), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();
    let (mut ws, hello) = connect_handset(addr).await;
    assert_eq!(hello["model"], "fake-parakeet");
    let pcm = synth_sine_pcm_i16(8_000, 8_000);

    stream_dictation_session(&mut ws, 1, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");
    store
        .update(Setting::Vocabulary(vec!["Klang".into(), "StickS3".into()]))
        .unwrap();
    stream_dictation_session(&mut ws, 2, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    // Hot-swap between sessions: the next session uses the new model.
    slot.set(Arc::new(whisper));
    store.update(Setting::Language("auto".into())).unwrap();
    stream_dictation_session(&mut ws, 3, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    assert_eq!(
        *parakeet_vocab.lock().unwrap(),
        vec![vec![], vec!["Klang".to_string(), "StickS3".to_string()]]
    );
    assert_eq!(
        *whisper_vocab.lock().unwrap(),
        vec![Vec::<String>::new()],
        "a model without vocabulary support gets no vocabulary"
    );
    assert_eq!(*whisper_languages.lock().unwrap(), vec![None]);

    drop(ws);
    let (_ws, hello) = connect_handset(addr).await;
    assert_eq!(
        hello["model"], "fake-whisper",
        "hello reports the active model"
    );
    handle.shutdown().await;
}

async fn next_event(rx: &mut mpsc::UnboundedReceiver<BridgeEvent>) -> BridgeEvent {
    tokio::time::timeout(Duration::from_secs(2), rx.recv())
        .await
        .expect("event within 2 s")
        .expect("event channel open")
}

#[tokio::test]
async fn emits_status_events_for_handset_and_dictation_sessions() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    let (paster, _) = FakePaster::new();
    let (events_tx, mut events) = mpsc::unbounded_channel();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge")
        .with_events(events_tx);
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _hello) = connect_handset(addr).await;
    let BridgeEvent::HandsetConnected { peer } = next_event(&mut events).await else {
        panic!("expected HandsetConnected first");
    };
    assert!(peer.ip().is_loopback());

    stream_dictation_session(&mut ws, 5, &synth_sine_pcm_i16(8_000, 8_000)).await;
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::Battery { pct: 84 }
    );
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::SessionStarted { session_id: 5 }
    );
    let BridgeEvent::SessionFinished {
        session_id: 5,
        outcome: SessionOutcome::Transcribed { .. },
    } = next_event(&mut events).await
    else {
        panic!("expected a transcribed SessionFinished");
    };
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    stream_dictation_session(&mut ws, 6, &synth_sine_pcm_i16(100, 8_000)).await;
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::Battery { pct: 84 }
    );
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::SessionStarted { session_id: 6 }
    );
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::SessionFinished {
            session_id: 6,
            outcome: SessionOutcome::Empty(EmptyReason::TooShort),
        }
    );
    assert_eq!(recv_json(&mut ws).await["type"], "empty");

    ws.send(Message::Text(
        r#"{"type":"start","session_id":7,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Text(r#"{"type":"cancel","session_id":7}"#.into()))
        .await
        .unwrap();
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::SessionStarted { session_id: 7 }
    );
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::SessionFinished {
            session_id: 7,
            outcome: SessionOutcome::Cancelled,
        }
    );

    ws.close(None).await.unwrap();
    assert_eq!(
        next_event(&mut events).await,
        BridgeEvent::HandsetDisconnected { peer }
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn closing_the_listener_disconnects_the_handset_and_the_port_can_be_rebound() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    let fake = Arc::new(fake);
    let bridge = Bridge::bind(
        test_config(),
        Arc::clone(&fake),
        Arc::new(FakePaster::new().0),
    )
    .await
    .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();
    let (mut ws, _hello) = connect_handset(addr).await;

    // Pause: the Handset sees its connection close, and new connections fail.
    handle.shutdown().await;
    let closed = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ws.next().await {
                None | Some(Err(_)) | Some(Ok(Message::Close(_))) => break,
                Some(Ok(_)) => continue,
            }
        }
    })
    .await;
    assert!(closed.is_ok(), "the Handset connection must close on pause");
    assert!(connect_raw(addr, Some("top-secret")).await.is_err());

    // Resume: the same fixed port binds again right away.
    let mut cfg = test_config();
    cfg.port = addr.port();
    let bridge = Bridge::bind(cfg, fake, Arc::new(FakePaster::new().0))
        .await
        .expect("rebind the same port after pause");
    let handle = bridge.spawn();
    let (_ws, hello) = connect_handset(addr).await;
    assert_eq!(hello["type"], "hello");
    handle.shutdown().await;
}

#[tokio::test]
async fn a_language_the_model_does_not_support_is_not_passed_to_it() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("config.toml");
    std::fs::write(
        &path,
        "bind_addr = \"127.0.0.1\"\nport = 0\nauth_token = \"top-secret\"\nlanguage = \"en\"\n",
    )
    .unwrap();
    let (store, _) = SettingsStore::load_or_create(&path).unwrap();

    let (mut pianissimo, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    pianissimo.languages = Some(LanguageSupport {
        languages: vec!["sv".into()],
        detects_language: false,
    });
    let languages = Arc::clone(&pianissimo.received_languages);

    let (paster, _) = FakePaster::new();
    let bridge = Bridge::bind(store.live(), Arc::new(pianissimo), Arc::new(paster))
        .await
        .expect("bind bridge");
    let addr = bridge.local_addr();
    let handle = bridge.spawn();
    let (mut ws, _) = connect_handset(addr).await;
    let pcm = synth_sine_pcm_i16(8_000, 8_000);

    stream_dictation_session(&mut ws, 1, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");
    store.update(Setting::Language("sv".into())).unwrap();
    stream_dictation_session(&mut ws, 2, &pcm).await;
    assert_eq!(recv_json(&mut ws).await["type"], "result");

    assert_eq!(
        *languages.lock().unwrap(),
        vec![None, Some("sv".to_string())],
        "English is unsupported, so the model falls back to its default"
    );
    handle.shutdown().await;
}

#[tokio::test]
async fn drops_a_handset_that_goes_silent_but_keeps_one_that_pings() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej.");
    let (paster, _) = FakePaster::new();
    let (events_tx, mut events_rx) = tokio::sync::mpsc::unbounded_channel();
    let bridge = Bridge::bind(test_config(), Arc::new(fake), Arc::new(paster))
        .await
        .expect("bind bridge")
        .with_events(events_tx)
        .with_handset_silence_timeout(Duration::from_millis(300));
    let addr = bridge.local_addr();
    let handle = bridge.spawn();

    let (mut ws, _hello) = connect_handset(addr).await;

    // Heartbeat pings every 100 ms keep the Handset connected past the 300 ms timeout.
    for _ in 0..8 {
        ws.send(Message::Ping(Vec::new().into())).await.unwrap();
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    let mut disconnected_early = false;
    while let Ok(event) = events_rx.try_recv() {
        if matches!(
            event,
            ptt_bridge::status::BridgeEvent::HandsetDisconnected { .. }
        ) {
            disconnected_early = true;
        }
    }
    assert!(!disconnected_early, "pinging Handset must stay connected");

    // Silence (battery dead / out of range): the Bridge drops it after the timeout.
    let dropped = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match events_rx.recv().await {
                Some(ptt_bridge::status::BridgeEvent::HandsetDisconnected { .. }) => break true,
                Some(_) => continue,
                None => break false,
            }
        }
    })
    .await
    .unwrap_or(false);
    assert!(dropped, "silent Handset should be disconnected");

    handle.shutdown().await;
}
