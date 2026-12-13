use crate::config::Config;
use crate::protocol::{
    BridgeMessage, EmptyReason, HandsetMessage, EXPECTED_SAMPLE_RATE, PROTOCOL_VERSION,
};
use crate::transcriber::{compute_rms, pcm_i16_le_to_f32, Transcriber};
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Instant;
use subtle::ConstantTimeEq;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

pub struct BridgeServer {
    listener: TcpListener,
    local_addr: SocketAddr,
    config: Arc<Config>,
    transcriber: Arc<dyn Transcriber>,
}

pub struct ServerHandle {
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl ServerHandle {
    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.task.await;
    }
}

struct SessionJob {
    session_id: u64,
    pcm_bytes: Vec<u8>,
    reply_tx: mpsc::UnboundedSender<BridgeMessage>,
}

struct ActiveSession {
    session_id: u64,
    pcm_bytes: Vec<u8>,
}

impl BridgeServer {
    pub async fn bind(
        config: Config,
        transcriber: Arc<dyn Transcriber>,
    ) -> Result<Self, std::io::Error> {
        let addr = format!("{}:{}", config.bind_addr, config.port);
        let listener = TcpListener::bind(&addr).await?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
            config: Arc::new(config),
            transcriber,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn spawn(self) -> ServerHandle {
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (active_conn_tx, active_conn_rx) = watch::channel(0u64);
        let active_conn_tx = Arc::new(active_conn_tx);
        let next_conn_id = Arc::new(AtomicU64::new(1));
        let (job_tx, job_rx) = mpsc::unbounded_channel::<SessionJob>();

        let worker_cfg = Arc::clone(&self.config);
        let worker_tr = Arc::clone(&self.transcriber);
        let worker = tokio::spawn(run_transcription_worker(job_rx, worker_cfg, worker_tr));

        let listener = self.listener;
        let config = self.config;
        let transcriber = self.transcriber;

        let task = tokio::spawn(async move {
            loop {
                tokio::select! {
                    _ = shutdown_rx.changed() => {
                        if *shutdown_rx.borrow() {
                            break;
                        }
                    }
                    accepted = listener.accept() => {
                        match accepted {
                            Ok((stream, peer)) => {
                                let cfg = Arc::clone(&config);
                                let tr = Arc::clone(&transcriber);
                                let jobs = job_tx.clone();
                                let conn_shutdown = shutdown_rx.clone();
                                let conn_tx = Arc::clone(&active_conn_tx);
                                let conn_rx = active_conn_rx.clone();
                                let conn_counter = Arc::clone(&next_conn_id);
                                tokio::spawn(async move {
                                    handle_connection(
                                        stream,
                                        peer,
                                        cfg,
                                        tr,
                                        jobs,
                                        conn_shutdown,
                                        conn_tx,
                                        conn_rx,
                                        conn_counter,
                                    )
                                    .await;
                                });
                            }
                            Err(err) => {
                                warn!("accept error: {err}");
                            }
                        }
                    }
                }
            }
            drop(job_tx);
            let _ = worker.await;
        });

        ServerHandle { shutdown_tx, task }
    }
}

async fn run_transcription_worker(
    mut rx: mpsc::UnboundedReceiver<SessionJob>,
    config: Arc<Config>,
    transcriber: Arc<dyn Transcriber>,
) {
    while let Some(job) = rx.recv().await {
        let cfg = Arc::clone(&config);
        let tr = Arc::clone(&transcriber);
        let session_id = job.session_id;
        let pcm_bytes = job.pcm_bytes;

        let response = tokio::task::spawn_blocking(move || {
            process_session(session_id, &pcm_bytes, &cfg, tr.as_ref())
        })
        .await
        .unwrap_or_else(|err| BridgeMessage::Error {
            session_id: Some(session_id),
            code: "worker_panic".into(),
            message: err.to_string(),
        });

        let _ = job.reply_tx.send(response);
    }
}

fn process_session(
    session_id: u64,
    pcm_bytes: &[u8],
    config: &Config,
    transcriber: &dyn Transcriber,
) -> BridgeMessage {
    let pcm_f32 = pcm_i16_le_to_f32(pcm_bytes);
    let min_samples = (EXPECTED_SAMPLE_RATE as u64 * config.min_duration_ms / 1_000) as usize;
    if pcm_f32.len() < min_samples {
        return BridgeMessage::Empty {
            session_id,
            reason: EmptyReason::TooShort,
        };
    }

    let rms = compute_rms(&pcm_f32);
    if rms < config.min_rms {
        return BridgeMessage::Empty {
            session_id,
            reason: EmptyReason::Silence,
        };
    }

    let started = Instant::now();
    match transcriber.transcribe(&pcm_f32) {
        Ok(raw_text) => {
            let text = raw_text.trim().to_string();
            if text.is_empty() {
                BridgeMessage::Empty {
                    session_id,
                    reason: EmptyReason::Blank,
                }
            } else {
                BridgeMessage::Result {
                    session_id,
                    text,
                    latency_ms: started.elapsed().as_millis() as u64,
                }
            }
        }
        Err(err) => BridgeMessage::Error {
            session_id: Some(session_id),
            code: "transcribe_failed".into(),
            message: err.to_string(),
        },
    }
}

fn verify_bearer_token(header_val: Option<&str>, expected_token: &str) -> bool {
    let Some(raw) = header_val else {
        return false;
    };
    let Some(token) = raw.strip_prefix("Bearer ") else {
        return false;
    };
    let a = token.as_bytes();
    let b = expected_token.as_bytes();
    a.len() == b.len() && bool::from(a.ct_eq(b))
}

#[allow(clippy::too_many_arguments)]
async fn handle_connection(
    stream: TcpStream,
    peer: SocketAddr,
    config: Arc<Config>,
    transcriber: Arc<dyn Transcriber>,
    job_tx: mpsc::UnboundedSender<SessionJob>,
    mut shutdown_rx: watch::Receiver<bool>,
    active_conn_tx: Arc<watch::Sender<u64>>,
    mut active_conn_rx: watch::Receiver<u64>,
    next_conn_id: Arc<AtomicU64>,
) {
    let _ = stream.set_nodelay(true);
    let expected = config.auth_token.clone();

    let ws_result = tokio_tungstenite::accept_hdr_async(
        stream,
        move |req: &Request, resp: Response| -> Result<Response, ErrorResponse> {
            let auth = req
                .headers()
                .get("Authorization")
                .and_then(|v| v.to_str().ok());
            if verify_bearer_token(auth, &expected) {
                Ok(resp)
            } else {
                let mut err = ErrorResponse::new(Some("Unauthorized".into()));
                *err.status_mut() = StatusCode::UNAUTHORIZED;
                Err(err)
            }
        },
    )
    .await;

    let ws = match ws_result {
        Ok(ws) => ws,
        Err(err) => {
            debug!("rejected or failed WS handshake from {peer}: {err}");
            return;
        }
    };

    // Only authenticated connections displace the previous Handset connection.
    let my_conn_id = next_conn_id.fetch_add(1, Ordering::Relaxed);
    let _ = active_conn_tx.send(my_conn_id);
    active_conn_rx.mark_unchanged();

    info!("Handset connected from {peer} (conn_id={my_conn_id})");
    let (mut ws_sink, mut ws_stream) = ws.split();
    let (reply_tx, mut reply_rx) = mpsc::unbounded_channel::<BridgeMessage>();

    let _ = reply_tx.send(BridgeMessage::Hello {
        v: PROTOCOL_VERSION,
        model: transcriber.model_name().to_string(),
        ready: true,
    });

    let writer = tokio::spawn(async move {
        while let Some(msg) = reply_rx.recv().await {
            match serde_json::to_string(&msg) {
                Ok(json) => {
                    if ws_sink.send(Message::Text(json.into())).await.is_err() {
                        break;
                    }
                }
                Err(err) => warn!("failed to serialize BridgeMessage: {err}"),
            }
        }
        let _ = ws_sink.send(Message::Close(None)).await;
    });

    let max_bytes = (EXPECTED_SAMPLE_RATE as usize) * 2 * (config.max_duration_s as usize);
    let mut active: Option<ActiveSession> = None;

    loop {
        let frame = tokio::select! {
            _ = shutdown_rx.changed() => {
                if *shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            _ = active_conn_rx.changed() => {
                if *active_conn_rx.borrow() != my_conn_id {
                    info!("Handset conn_id={my_conn_id} replaced by newer authenticated connection");
                    break;
                }
                continue;
            }
            next = ws_stream.next() => match next {
                Some(f) => f,
                None => break,
            }
        };
        match frame {
            Ok(Message::Text(txt)) => match serde_json::from_str::<HandsetMessage>(&txt) {
                Ok(HandsetMessage::Start {
                    session_id,
                    sample_rate,
                    battery_pct,
                }) => {
                    if sample_rate != EXPECTED_SAMPLE_RATE {
                        let _ = reply_tx.send(BridgeMessage::Error {
                            session_id: Some(session_id),
                            code: "unsupported_sample_rate".into(),
                            message: format!(
                                "expected {EXPECTED_SAMPLE_RATE} Hz, got {sample_rate} Hz"
                            ),
                        });
                        continue;
                    }
                    debug!("Dictation Session {session_id} started (battery={battery_pct:?})");
                    active = Some(ActiveSession {
                        session_id,
                        pcm_bytes: Vec::with_capacity(64 * 1024),
                    });
                }
                Ok(HandsetMessage::Stop { session_id }) => {
                    if let Some(sess) = active.take() {
                        if sess.session_id == session_id {
                            let _ = job_tx.send(SessionJob {
                                session_id,
                                pcm_bytes: sess.pcm_bytes,
                                reply_tx: reply_tx.clone(),
                            });
                        } else {
                            let _ = reply_tx.send(BridgeMessage::Error {
                                session_id: Some(session_id),
                                code: "session_mismatch".into(),
                                message: format!(
                                    "active session {}, got stop for {session_id}",
                                    sess.session_id
                                ),
                            });
                        }
                    }
                }
                Ok(HandsetMessage::Cancel { session_id }) => {
                    if let Some(sess) = active.as_ref() {
                        if sess.session_id == session_id {
                            debug!("Dictation Session {session_id} cancelled");
                            active = None;
                        }
                    }
                }
                Err(err) => {
                    let _ = reply_tx.send(BridgeMessage::Error {
                        session_id: None,
                        code: "invalid_message".into(),
                        message: err.to_string(),
                    });
                }
            },
            Ok(Message::Binary(bytes)) => {
                if let Some(sess) = active.as_mut() {
                    let remaining = max_bytes.saturating_sub(sess.pcm_bytes.len());
                    if remaining > 0 {
                        let take = bytes.len().min(remaining);
                        sess.pcm_bytes.extend_from_slice(&bytes[..take]);
                    }
                }
            }
            Ok(Message::Ping(_)) | Ok(Message::Pong(_)) | Ok(Message::Frame(_)) => {}
            Ok(Message::Close(_)) => break,
            Err(err) => {
                debug!("WS read error from {peer}: {err}");
                break;
            }
        }
    }

    drop(reply_tx);
    let _ = writer.await;
    info!("Handset disconnected from {peer}");
}
