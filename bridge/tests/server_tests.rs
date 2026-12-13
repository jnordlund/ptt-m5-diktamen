use futures_util::{SinkExt, StreamExt};
use ptt_bridge::config::Config;
use ptt_bridge::server::BridgeServer;
use ptt_bridge::transcriber::{TranscribeError, Transcriber};
use std::sync::{Arc, Mutex};
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::{Error as WsError, Message};

struct FakeTranscriber {
    model_name: String,
    responses: Arc<Mutex<std::collections::VecDeque<String>>>,
    default_response: String,
    delay: std::time::Duration,
    received_lengths: Arc<Mutex<Vec<usize>>>,
}

impl FakeTranscriber {
    fn new(model_name: &str, response: &str) -> (Self, Arc<Mutex<Vec<usize>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                model_name: model_name.into(),
                responses: Arc::new(Mutex::new(std::collections::VecDeque::new())),
                default_response: response.into(),
                delay: std::time::Duration::ZERO,
                received_lengths: Arc::clone(&log),
            },
            log,
        )
    }

    fn with_responses(
        model_name: &str,
        responses: Vec<&str>,
        delay: std::time::Duration,
    ) -> (Self, Arc<Mutex<Vec<usize>>>) {
        let log = Arc::new(Mutex::new(Vec::new()));
        (
            Self {
                model_name: model_name.into(),
                responses: Arc::new(Mutex::new(
                    responses.into_iter().map(String::from).collect(),
                )),
                default_response: String::new(),
                delay,
                received_lengths: Arc::clone(&log),
            },
            log,
        )
    }
}

impl Transcriber for FakeTranscriber {
    fn model_name(&self) -> &str {
        &self.model_name
    }

    fn transcribe(&self, pcm_f32: &[f32]) -> Result<String, TranscribeError> {
        if !self.delay.is_zero() {
            std::thread::sleep(self.delay);
        }
        self.received_lengths.lock().unwrap().push(pcm_f32.len());
        let next = self.responses.lock().unwrap().pop_front();
        Ok(next.unwrap_or_else(|| self.default_response.clone()))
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

#[tokio::test]
async fn rejects_missing_or_wrong_bearer_token_with_401_and_greets_valid_handset() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Hej världen.");
    let transcriber: Arc<dyn Transcriber> = Arc::new(fake);
    let server = BridgeServer::bind(test_config(), transcriber)
        .await
        .expect("bind server");
    let addr = server.local_addr();
    let handle = server.spawn();

    // 1. Missing Authorization header -> 401
    let err = tokio_tungstenite::connect_async(format!("ws://{addr}/ws"))
        .await
        .expect_err("missing token must fail");
    match err {
        WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
        other => panic!("expected HTTP 401, got {other:?}"),
    }

    // 2. Wrong Bearer token -> 401
    let mut bad_req = format!("ws://{addr}/ws").into_client_request().unwrap();
    bad_req
        .headers_mut()
        .insert("Authorization", "Bearer wrong-token".parse().unwrap());
    let err = tokio_tungstenite::connect_async(bad_req)
        .await
        .expect_err("wrong token must fail");
    match err {
        WsError::Http(resp) => assert_eq!(resp.status(), StatusCode::UNAUTHORIZED),
        other => panic!("expected HTTP 401, got {other:?}"),
    }

    // 3. Valid Bearer token -> upgrades and immediately receives hello
    let mut ok_req = format!("ws://{addr}/ws").into_client_request().unwrap();
    ok_req
        .headers_mut()
        .insert("Authorization", "Bearer top-secret".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(ok_req)
        .await
        .expect("valid token must connect");

    let first = ws
        .next()
        .await
        .expect("hello frame")
        .expect("valid ws msg");
    let Message::Text(txt) = first else {
        panic!("expected text hello frame, got {first:?}");
    };
    let val: serde_json::Value = serde_json::from_str(&txt).expect("valid json");
    assert_eq!(val["type"], "hello");
    assert_eq!(val["v"], 1);
    assert_eq!(val["model"], "fake-pianissimo");
    assert_eq!(val["ready"], true);

    handle.shutdown().await;
}

#[tokio::test]
async fn transcribes_valid_dictation_session_and_returns_result_with_latency() {
    let (fake, seen) = FakeTranscriber::new("fake-pianissimo", "Hej världen.");
    let server = BridgeServer::bind(test_config(), Arc::new(fake))
        .await
        .expect("bind server");
    let addr = server.local_addr();
    let handle = server.spawn();

    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("Authorization", "Bearer top-secret".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let _hello = ws.next().await.unwrap().unwrap();

    ws.send(Message::Text(
        r#"{"type":"start","session_id":7,"sample_rate":16000,"battery_pct":84}"#.into(),
    ))
    .await
    .unwrap();

    // Stream 0.5 s (8000 samples = 16000 bytes) in 40 ms (1280 B) frames
    let pcm = synth_sine_pcm_i16(8_000, 8_000);
    for chunk in pcm.chunks(1280) {
        ws.send(Message::Binary(chunk.to_vec().into()))
            .await
            .unwrap();
    }

    ws.send(Message::Text(r#"{"type":"stop","session_id":7}"#.into()))
        .await
        .unwrap();

    let reply = ws.next().await.expect("result frame").expect("valid ws msg");
    let Message::Text(txt) = reply else {
        panic!("expected text result frame, got {reply:?}");
    };
    let val: serde_json::Value = serde_json::from_str(&txt).unwrap();
    assert_eq!(val["type"], "result");
    assert_eq!(val["session_id"], 7);
    assert_eq!(val["text"], "Hej världen.");
    assert!(val["latency_ms"].is_u64());
    assert_eq!(*seen.lock().unwrap(), vec![8_000]);

    handle.shutdown().await;
}

#[tokio::test]
async fn new_authenticated_handset_replaces_existing_connection_but_unauthorized_does_not() {
    let (fake, _) = FakeTranscriber::new("fake-pianissimo", "Andra enheten.");
    let server = BridgeServer::bind(test_config(), Arc::new(fake))
        .await
        .expect("bind server");
    let addr = server.local_addr();
    let handle = server.spawn();

    let connect = |token: &str| {
        let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
        req.headers_mut()
            .insert("Authorization", format!("Bearer {token}").parse().unwrap());
        tokio_tungstenite::connect_async(req)
    };

    // Handset 1 connects
    let (mut ws1, _) = connect("top-secret").await.unwrap();
    let _hello1 = ws1.next().await.unwrap().unwrap();

    // Unauthorized attempt must NOT displace Handset 1
    assert!(connect("bad-token").await.is_err());

    // Handset 2 connects with valid token -> displaces Handset 1
    let (mut ws2, _) = connect("top-secret").await.unwrap();
    let _hello2 = ws2.next().await.unwrap().unwrap();

    let closed = tokio::time::timeout(std::time::Duration::from_millis(500), async {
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

    // Handset 2 still works normally
    ws2.send(Message::Text(
        r#"{"type":"start","session_id":1,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws2.send(Message::Binary(synth_sine_pcm_i16(6_000, 8_000).into()))
        .await
        .unwrap();
    ws2.send(Message::Text(r#"{"type":"stop","session_id":1}"#.into()))
        .await
        .unwrap();
    let Message::Text(reply) = ws2.next().await.unwrap().unwrap() else {
        panic!("expected result on handset 2");
    };
    let val: serde_json::Value = serde_json::from_str(&reply).unwrap();
    assert_eq!(val["type"], "result");
    assert_eq!(val["text"], "Andra enheten.");

    handle.shutdown().await;
}

#[tokio::test]
async fn filters_too_short_silent_blank_and_cancelled_sessions_without_wedging() {
    let (fake, seen) = FakeTranscriber::with_responses(
        "fake-pianissimo",
        vec!["   \n  ", "Fungerar!"],
        std::time::Duration::ZERO,
    );
    let server = BridgeServer::bind(test_config(), Arc::new(fake))
        .await
        .expect("bind server");
    let addr = server.local_addr();
    let handle = server.spawn();

    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("Authorization", "Bearer top-secret".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let _hello = ws.next().await.unwrap().unwrap();

    // 1. Too short (100 ms = 1600 samples < 250 ms)
    ws.send(Message::Text(
        r#"{"type":"start","session_id":10,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(synth_sine_pcm_i16(1_600, 8_000).into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"stop","session_id":10}"#.into()))
        .await
        .unwrap();
    let Message::Text(t10) = ws.next().await.unwrap().unwrap() else {
        panic!("expected empty for session 10");
    };
    let v10: serde_json::Value = serde_json::from_str(&t10).unwrap();
    assert_eq!(v10["type"], "empty");
    assert_eq!(v10["session_id"], 10);
    assert_eq!(v10["reason"], "too_short");

    // 2. Silence (500 ms of zeros)
    ws.send(Message::Text(
        r#"{"type":"start","session_id":11,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(vec![0u8; 8_000 * 2].into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"stop","session_id":11}"#.into()))
        .await
        .unwrap();
    let Message::Text(t11) = ws.next().await.unwrap().unwrap() else {
        panic!("expected empty for session 11");
    };
    let v11: serde_json::Value = serde_json::from_str(&t11).unwrap();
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
    ws.send(Message::Text(
        r#"{"type":"start","session_id":13,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(synth_sine_pcm_i16(8_000, 8_000).into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"stop","session_id":13}"#.into()))
        .await
        .unwrap();
    let Message::Text(t13) = ws.next().await.unwrap().unwrap() else {
        panic!("expected empty for session 13");
    };
    let v13: serde_json::Value = serde_json::from_str(&t13).unwrap();
    assert_eq!(v13["type"], "empty");
    assert_eq!(v13["session_id"], 13);
    assert_eq!(v13["reason"], "blank");

    // 5. Subsequent valid session succeeds cleanly
    ws.send(Message::Text(
        r#"{"type":"start","session_id":14,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(synth_sine_pcm_i16(8_000, 8_000).into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"stop","session_id":14}"#.into()))
        .await
        .unwrap();
    let Message::Text(t14) = ws.next().await.unwrap().unwrap() else {
        panic!("expected result for session 14");
    };
    let v14: serde_json::Value = serde_json::from_str(&t14).unwrap();
    assert_eq!(v14["type"], "result");
    assert_eq!(v14["session_id"], 14);
    assert_eq!(v14["text"], "Fungerar!");

    // Transcriber was only invoked for sessions 13 and 14 (never 10, 11, or 12)
    assert_eq!(*seen.lock().unwrap(), vec![8_000, 8_000]);

    handle.shutdown().await;
}

#[tokio::test]
async fn enforces_max_duration_cap_serializes_sessions_and_replies_to_idle_ping() {
    let mut cfg = test_config();
    cfg.max_duration_s = 1; // 16,000 samples = 32,000 bytes cap for fast test
    let (fake, seen) = FakeTranscriber::with_responses(
        "fake-pianissimo",
        vec!["Första.", "Andra."],
        std::time::Duration::from_millis(40),
    );
    let server = BridgeServer::bind(cfg, Arc::new(fake))
        .await
        .expect("bind server");
    let addr = server.local_addr();
    let handle = server.spawn();

    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("Authorization", "Bearer top-secret".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();
    let _hello = ws.next().await.unwrap().unwrap();

    // Idle Ping must get an immediate Pong
    ws.send(Message::Ping(b"hb".to_vec().into())).await.unwrap();
    let pong = tokio::time::timeout(std::time::Duration::from_millis(500), ws.next())
        .await
        .expect("pong must arrive promptly while idle")
        .unwrap()
        .unwrap();
    assert_eq!(pong, Message::Pong(b"hb".to_vec().into()));

    // Session 20: sends 24,000 samples (1.5 s) -> capped at 16,000 samples (1.0 s)
    ws.send(Message::Text(
        r#"{"type":"start","session_id":20,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(synth_sine_pcm_i16(24_000, 8_000).into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"stop","session_id":20}"#.into()))
        .await
        .unwrap();

    // Immediately queue Session 21 before Session 20 finishes transcribing
    ws.send(Message::Text(
        r#"{"type":"start","session_id":21,"sample_rate":16000}"#.into(),
    ))
    .await
    .unwrap();
    ws.send(Message::Binary(synth_sine_pcm_i16(6_000, 8_000).into()))
        .await
        .unwrap();
    ws.send(Message::Text(r#"{"type":"stop","session_id":21}"#.into()))
        .await
        .unwrap();

    let Message::Text(t20) = ws.next().await.unwrap().unwrap() else {
        panic!("expected result 20");
    };
    let Message::Text(t21) = ws.next().await.unwrap().unwrap() else {
        panic!("expected result 21");
    };
    let v20: serde_json::Value = serde_json::from_str(&t20).unwrap();
    let v21: serde_json::Value = serde_json::from_str(&t21).unwrap();
    assert_eq!(v20["session_id"], 20);
    assert_eq!(v20["text"], "Första.");
    assert_eq!(v21["session_id"], 21);
    assert_eq!(v21["text"], "Andra.");
    assert_eq!(*seen.lock().unwrap(), vec![16_000, 6_000]);

    handle.shutdown().await;
}
