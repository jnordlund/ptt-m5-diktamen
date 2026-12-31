use crate::model::TranscriberSlot;
use crate::paster::Paster;
use crate::protocol::{
    BridgeMessage, ErrorCode, HandsetMessage, EXPECTED_SAMPLE_RATE, PROTOCOL_VERSION,
};
use crate::session::{run_worker, WorkerJob};
use crate::settings::LiveConfig;
use crate::status::{BridgeEvent, EventSink, SessionOutcome};
use futures_util::{SinkExt, StreamExt};
use std::net::SocketAddr;
use std::sync::{Arc, Mutex};
use std::time::Duration;
use subtle::ConstantTimeEq;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, oneshot, watch};
use tokio::task::JoinHandle;
use tokio_tungstenite::tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tokio_tungstenite::tungstenite::http::StatusCode;
use tokio_tungstenite::tungstenite::Message;
use tracing::{debug, info, warn};

/// Drop a Handset that has sent nothing (not even its 45 s heartbeat ping) for this
/// long. Deep sleep closes the socket cleanly, but a Handset whose battery dies, is
/// switched off or leaves Wi-Fi range never does, and would otherwise look connected
/// (full-strength menu bar icon) until the OS gave up on the TCP connection.
pub const HANDSET_SILENCE_TIMEOUT: Duration = Duration::from_secs(120);

pub struct Bridge {
    listener: TcpListener,
    local_addr: SocketAddr,
    config: LiveConfig,
    model_slot: TranscriberSlot,
    paster: Arc<dyn Paster>,
    events: EventSink,
    silence_timeout: Duration,
}

pub struct BridgeHandle {
    shutdown_tx: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl BridgeHandle {
    pub async fn shutdown(self) {
        let _ = self.shutdown_tx.send(true);
        let _ = self.task.await;
    }
}

/// Ensures at most one authenticated Handset connection is active at a time.
/// Claiming the slot atomically signals the previous Handset connection to close.
#[derive(Default)]
struct HandsetSlot {
    displace_active: Mutex<Option<oneshot::Sender<()>>>,
}

impl HandsetSlot {
    fn claim(&self) -> oneshot::Receiver<()> {
        let (tx, rx) = oneshot::channel();
        let prev = self
            .displace_active
            .lock()
            .expect("handset slot mutex poisoned")
            .replace(tx);
        if let Some(old_tx) = prev {
            let _ = old_tx.send(());
        }
        rx
    }
}

#[derive(Clone)]
struct BridgeContext {
    bridge_id: u64,
    config: LiveConfig,
    events: EventSink,
    model_slot: TranscriberSlot,
    job_tx: mpsc::UnboundedSender<WorkerJob>,
    shutdown_rx: watch::Receiver<bool>,
    handset_slot: Arc<HandsetSlot>,
    silence_timeout: Duration,
}

struct ActiveDictation {
    session_id: u64,
    pcm_bytes: Vec<u8>,
}

impl Bridge {
    pub async fn bind(
        config: impl Into<LiveConfig>,
        model_slot: impl Into<TranscriberSlot>,
        paster: Arc<dyn Paster>,
    ) -> Result<Self, std::io::Error> {
        let config = config.into();
        let model_slot = model_slot.into();
        let addr = {
            let cfg = config.get();
            format!("{}:{}", cfg.bind_addr, cfg.port)
        };
        let listener = TcpListener::bind(&addr).await?;
        let local_addr = listener.local_addr()?;
        Ok(Self {
            listener,
            local_addr,
            config,
            model_slot,
            paster,
            events: EventSink::default(),
            silence_timeout: HANDSET_SILENCE_TIMEOUT,
        })
    }

    /// Override [`HANDSET_SILENCE_TIMEOUT`] (tests use a short one).
    pub fn with_handset_silence_timeout(mut self, timeout: Duration) -> Self {
        self.silence_timeout = timeout;
        self
    }

    /// Publish [`BridgeEvent`]s (Handset connection, battery, sessions) to `tx`.
    pub fn with_events(mut self, tx: mpsc::UnboundedSender<BridgeEvent>) -> Self {
        self.events = EventSink::new(tx);
        self
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    pub fn spawn(self) -> BridgeHandle {
        let (shutdown_tx, mut shutdown_rx) = watch::channel(false);
        let (job_tx, job_rx) = mpsc::unbounded_channel::<WorkerJob>();

        let worker = tokio::spawn(run_worker(
            job_rx,
            self.config.clone(),
            self.model_slot.clone(),
            Arc::clone(&self.paster),
            self.events.clone(),
        ));

        // The reply cache lives exactly as long as this listener's worker.
        let ctx = BridgeContext {
            bridge_id: getrandom::u64().expect("OS random number generator unavailable"),
            config: self.config,
            events: self.events,
            model_slot: self.model_slot,
            job_tx,
            shutdown_rx: shutdown_rx.clone(),
            handset_slot: Arc::new(HandsetSlot::default()),
            silence_timeout: self.silence_timeout,
        };
        let listener = self.listener;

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
                                let conn_ctx = ctx.clone();
                                tokio::spawn(async move {
                                    handle_handset(stream, peer, conn_ctx).await;
                                });
                            }
                            Err(err) => {
                                warn!("accept error: {err}");
                            }
                        }
                    }
                }
            }
            drop(ctx);
            let _ = worker.await;
        });

        BridgeHandle { shutdown_tx, task }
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

async fn handle_handset(stream: TcpStream, peer: SocketAddr, mut ctx: BridgeContext) {
    let _ = stream.set_nodelay(true);
    let config = ctx.config.get();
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

    let mut displaced_rx = ctx.handset_slot.claim();
    info!("Handset connected from {peer}");
    ctx.events.emit(BridgeEvent::HandsetConnected { peer });

    let (mut ws_sink, mut ws_stream) = ws.split();
    let (reply_tx, mut reply_rx) = mpsc::unbounded_channel::<BridgeMessage>();

    let _ = reply_tx.send(BridgeMessage::Hello {
        v: PROTOCOL_VERSION,
        bridge_id: ctx.bridge_id,
        model: ctx.model_slot.get().model_name().to_string(),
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
    let mut active: Option<ActiveDictation> = None;

    loop {
        let frame = tokio::select! {
            _ = ctx.shutdown_rx.changed() => {
                if *ctx.shutdown_rx.borrow() {
                    break;
                }
                continue;
            }
            _ = &mut displaced_rx => {
                info!("Handset from {peer} replaced by newer authenticated connection");
                break;
            }
            next = tokio::time::timeout(ctx.silence_timeout, ws_stream.next()) => match next {
                Ok(Some(f)) => f,
                Ok(None) => break,
                Err(_) => {
                    info!(
                        "No frames from Handset {peer} for {} s; dropping the silent connection",
                        ctx.silence_timeout.as_secs()
                    );
                    break;
                }
            }
        };

        match frame {
            Ok(Message::Text(txt)) => {
                handle_control_message(&txt, &mut active, &ctx.job_tx, &reply_tx, &ctx.events);
            }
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

    if let Some(abandoned) = active.take() {
        ctx.events.emit(BridgeEvent::SessionFinished {
            session_id: abandoned.session_id,
            outcome: SessionOutcome::Cancelled,
        });
    }
    drop(reply_tx);
    let _ = writer.await;
    info!("Handset disconnected from {peer}");
    ctx.events.emit(BridgeEvent::HandsetDisconnected { peer });
}

fn handle_control_message(
    txt: &str,
    active: &mut Option<ActiveDictation>,
    job_tx: &mpsc::UnboundedSender<WorkerJob>,
    reply_tx: &mpsc::UnboundedSender<BridgeMessage>,
    events: &EventSink,
) {
    match serde_json::from_str::<HandsetMessage>(txt) {
        Ok(HandsetMessage::Start {
            session_id,
            sample_rate,
            battery_pct,
        }) => {
            if sample_rate != EXPECTED_SAMPLE_RATE {
                let _ = reply_tx.send(BridgeMessage::Error {
                    session_id: Some(session_id),
                    code: ErrorCode::UnsupportedSampleRate,
                    message: format!("expected {EXPECTED_SAMPLE_RATE} Hz, got {sample_rate} Hz"),
                });
                return;
            }
            debug!("Dictation Session {session_id} started (battery={battery_pct:?})");
            if let Some(pct) = battery_pct {
                events.emit(BridgeEvent::Battery { pct });
            }
            events.emit(BridgeEvent::SessionStarted { session_id });
            *active = Some(ActiveDictation {
                session_id,
                pcm_bytes: Vec::with_capacity(64 * 1024),
            });
        }
        Ok(HandsetMessage::Stop {
            session_id,
            boot_id,
        }) => {
            if active.as_ref().map(|s| s.session_id) == Some(session_id) {
                let sess = active.take().expect("checked above");
                let _ = job_tx.send(WorkerJob::Dictation {
                    session_id,
                    boot_id,
                    pcm_bytes: sess.pcm_bytes,
                    reply_tx: reply_tx.clone(),
                });
            } else if let Some(curr) = active.as_ref() {
                let _ = reply_tx.send(BridgeMessage::Error {
                    session_id: Some(session_id),
                    code: ErrorCode::SessionMismatch,
                    message: format!(
                        "active session {}, got stop for {session_id}",
                        curr.session_id
                    ),
                });
            }
        }
        Ok(HandsetMessage::Cancel { session_id }) => {
            if active.as_ref().map(|s| s.session_id) == Some(session_id) {
                debug!("Dictation Session {session_id} cancelled");
                *active = None;
                events.emit(BridgeEvent::SessionFinished {
                    session_id,
                    outcome: SessionOutcome::Cancelled,
                });
            }
        }
        Ok(HandsetMessage::Enter) => {
            debug!("Handset requested Enter keypress");
            let _ = job_tx.send(WorkerJob::Enter {
                reply_tx: reply_tx.clone(),
            });
        }
        Err(err) => {
            let _ = reply_tx.send(BridgeMessage::Error {
                session_id: None,
                code: ErrorCode::InvalidMessage,
                message: err.to_string(),
            });
        }
    }
}
