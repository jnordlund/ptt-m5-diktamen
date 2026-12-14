use futures_util::{SinkExt, StreamExt};
use ptt_bridge::config::Config;
use ptt_bridge::mdns::MdnsAdvertiser;
use ptt_bridge::paster::NoopPaster;
use ptt_bridge::transcriber::LocalTranscriber;
use ptt_bridge::ws::Bridge;
use std::process::Command;
use std::sync::Arc;
use tokio_tungstenite::tungstenite::client::IntoClientRequest;
use tokio_tungstenite::tungstenite::Message;

/// Synthesize Swedish speech via macOS `say` + `afconvert` to 16 kHz 16-bit LE mono PCM.
fn synthesize_swedish_pcm_16k(phrase: &str) -> Vec<u8> {
    let tmp = std::env::temp_dir();
    let aiff = tmp.join("ptt_bridge_live_test.aiff");
    let raw = tmp.join("ptt_bridge_live_test.pcm");

    let status = Command::new("say")
        .args(["-v", "Alva", "-o"])
        .arg(&aiff)
        .arg(phrase)
        .status()
        .expect("run macOS say");
    assert!(status.success(), "macOS say failed");

    let status = Command::new("afconvert")
        .args(["-f", "WAVE", "-d", "LEI16@16000", "-c", "1"])
        .arg(&aiff)
        .arg(&raw)
        .status()
        .expect("run afconvert to wav");
    assert!(status.success(), "afconvert wav failed");

    let wav = std::fs::read(&raw).expect("read converted wav");
    let _ = std::fs::remove_file(&aiff);
    let _ = std::fs::remove_file(&raw);

    // Locate the 'data' chunk in the WAV file to extract raw PCM bytes.
    let pos = wav
        .windows(4)
        .position(|w| w == b"data")
        .expect("WAV missing data chunk");
    let data_len =
        u32::from_le_bytes([wav[pos + 4], wav[pos + 5], wav[pos + 6], wav[pos + 7]]) as usize;
    let start = pos + 8;
    wav[start..start + data_len].to_vec()
}

#[tokio::test]
#[ignore = "requires local pianissimo-sv-Q8_0.gguf, Apple Metal, and macOS say/afconvert"]
async fn live_metal_transcribes_swedish_speech_and_advertises_mdns() {
    let cfg = Config::from_toml_str(
        r#"
bind_addr = "127.0.0.1"
port = 0
auth_token = "live-test-token"
"#,
    )
    .expect("valid config");

    let transcriber = Arc::new(
        LocalTranscriber::load_and_warmup(&cfg.model_path, cfg.language_hint())
            .expect("load Pianissimo on Metal"),
    );
    let bridge = Bridge::bind(cfg, transcriber, Arc::new(NoopPaster))
        .await
        .expect("bind live bridge");
    let addr = bridge.local_addr();
    let mdns = MdnsAdvertiser::start(addr.port()).expect("start mDNS advertiser");
    let handle = bridge.spawn();

    // Verify macOS dns-sd discovers _m5ptt._tcp
    let mut dns_sd = Command::new("dns-sd")
        .args(["-B", "_m5ptt._tcp", "local."])
        .stdout(std::process::Stdio::piped())
        .spawn()
        .expect("spawn dns-sd");
    tokio::time::sleep(std::time::Duration::from_secs(2)).await;
    let _ = dns_sd.kill();
    let dns_out = dns_sd.wait_with_output().expect("read dns-sd output");
    let dns_stdout = String::from_utf8_lossy(&dns_out.stdout);
    println!("dns-sd -B output:\n{dns_stdout}");
    assert!(
        dns_stdout.contains("ptt-bridge"),
        "expected dns-sd to discover ptt-bridge, got:\n{dns_stdout}"
    );

    // Stream real synthesized Swedish speech in 40 ms (1280 B) WebSocket binary frames
    let pcm = synthesize_swedish_pcm_16k("Hej, det här är ett svenskt dikteringstest.");
    assert!(pcm.len() > 16_000, "expected >0.5s of synthesized speech");

    let mut req = format!("ws://{addr}/ws").into_client_request().unwrap();
    req.headers_mut()
        .insert("Authorization", "Bearer live-test-token".parse().unwrap());
    let (mut ws, _) = tokio_tungstenite::connect_async(req).await.unwrap();

    let Message::Text(hello_txt) = ws.next().await.unwrap().unwrap() else {
        panic!("expected hello");
    };
    let hello: serde_json::Value = serde_json::from_str(&hello_txt).unwrap();
    assert_eq!(hello["type"], "hello");
    assert_eq!(hello["model"], "pianissimo-sv-Q8_0");

    ws.send(Message::Text(
        r#"{"type":"start","session_id":1,"sample_rate":16000,"battery_pct":95}"#.into(),
    ))
    .await
    .unwrap();
    for chunk in pcm.chunks(1280) {
        ws.send(Message::Binary(chunk.to_vec().into()))
            .await
            .unwrap();
    }
    ws.send(Message::Text(r#"{"type":"stop","session_id":1}"#.into()))
        .await
        .unwrap();

    let Message::Text(res_txt) = ws.next().await.unwrap().unwrap() else {
        panic!("expected result frame");
    };
    let res: serde_json::Value = serde_json::from_str(&res_txt).unwrap();
    println!("Live Pianissimo result: {res}");
    assert_eq!(res["type"], "result");
    assert_eq!(res["session_id"], 1);
    let text = res["text"].as_str().unwrap().to_lowercase();
    assert!(
        text.contains("hej") && text.contains("svenskt"),
        "unexpected Swedish transcript: {text:?}"
    );
    assert!(res["latency_ms"].as_u64().unwrap() < 2_000);

    mdns.shutdown();
    handle.shutdown().await;
}
