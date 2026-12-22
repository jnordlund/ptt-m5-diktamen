//! Bridge lifecycle shared by the headless CLI and the menu bar app.

use crate::mdns::MdnsAdvertiser;
use crate::model::{ModelLoader, ModelManager};
use crate::paster::{default_paster, is_accessibility_trusted, Paster};
use crate::settings::{LiveConfig, SettingsStore};
use crate::status::{BridgeEvent, EventSink};
use crate::transcriber::{LocalTranscriber, Transcriber};
use crate::ws::{Bridge, BridgeHandle};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{error, info, warn};

pub type ServiceError = Box<dyn std::error::Error + Send + Sync>;

/// How often the Accessibility (TCC) grant is re-checked.
pub const ACCESSIBILITY_POLL: Duration = Duration::from_secs(5);

/// A started Bridge: model hot-swap, plus (unless paused) the WebSocket
/// listener, worker and mDNS advertisement.
pub struct RunningBridge {
    store: Arc<SettingsStore>,
    events: Option<mpsc::UnboundedSender<BridgeEvent>>,
    sink: EventSink,
    paster: Arc<dyn Paster>,
    models: ModelManager,
    /// `None` while dictation is paused.
    listener: Option<Listener>,
}

struct Listener {
    handle: BridgeHandle,
    mdns: MdnsAdvertiser,
}

impl Listener {
    /// Withdraw mDNS first so the Handset stops finding us, then close the
    /// listener. The returned handle finishes once queued Dictation Sessions
    /// are done.
    fn close(self) -> BridgeHandle {
        self.mdns.shutdown();
        self.handle
    }
}

impl RunningBridge {
    /// Load and warm up the configured model, bind the listener and advertise over mDNS.
    pub async fn start(
        store: &Arc<SettingsStore>,
        events: Option<mpsc::UnboundedSender<BridgeEvent>>,
    ) -> Result<Self, ServiceError> {
        let model_path = store.current().model_path.clone();
        Self::start_with_model(store, model_path, events).await
    }

    /// Like [`RunningBridge::start`] with the model at `model_path`, which is
    /// saved to `config.toml` once it has loaded.
    pub async fn start_with_model(
        store: &Arc<SettingsStore>,
        model_path: PathBuf,
        events: Option<mpsc::UnboundedSender<BridgeEvent>>,
    ) -> Result<Self, ServiceError> {
        let config = store.current();
        let sink = events.clone().map(EventSink::new).unwrap_or_default();

        let models = ModelManager::load(
            model_path,
            Arc::clone(store),
            local_model_loader(store.live()),
            sink.clone(),
        )
        .await?;

        let mut bridge = Self {
            store: Arc::clone(store),
            events,
            sink,
            paster: default_paster(Duration::from_millis(config.restore_delay_ms)),
            models,
            listener: None,
        };
        bridge.listener = Some(bridge.listen().await?);
        Ok(bridge)
    }

    async fn listen(&self) -> Result<Listener, ServiceError> {
        let mut bridge = Bridge::bind(
            self.store.live(),
            self.models.slot(),
            Arc::clone(&self.paster),
        )
        .await?;
        if let Some(tx) = &self.events {
            bridge = bridge.with_events(tx.clone());
        }
        let local_addr = bridge.local_addr();
        info!("Bridge WebSocket listening on ws://{local_addr}/ws");
        let mdns = MdnsAdvertiser::start(local_addr.port())?;
        Ok(Listener {
            handle: bridge.spawn(),
            mdns,
        })
    }

    /// Model listing and hot-swap, for the Status Menu.
    pub fn models(&self) -> &ModelManager {
        &self.models
    }

    /// Pause: withdraw mDNS and close the listener, so the Handset shows
    /// offline; a Dictation Session already queued still finishes. Resume:
    /// bind and advertise again. The model stays loaded either way.
    pub async fn set_paused(&mut self, paused: bool) {
        match (paused, self.listener.take()) {
            (true, Some(listener)) => {
                info!("Pausing dictation");
                let handle = listener.close();
                self.sink.emit(BridgeEvent::Paused(true));
                handle.shutdown().await;
            }
            (false, None) => {
                info!("Resuming dictation");
                match self.listen().await {
                    Ok(listener) => {
                        self.listener = Some(listener);
                        self.sink.emit(BridgeEvent::Paused(false));
                    }
                    Err(err) => {
                        error!("Could not resume dictation: {err}");
                        self.sink.emit(BridgeEvent::ResumeFailed {
                            message: err.to_string(),
                        });
                    }
                }
            }
            // Already in the requested state.
            (_, listener) => self.listener = listener,
        }
    }

    pub async fn shutdown(self) {
        drop(self.models);
        if let Some(listener) = self.listener {
            listener.close().shutdown().await;
        }
    }
}

/// Loads `transcribe-cpp` models, warming up with the configured language.
fn local_model_loader(config: LiveConfig) -> ModelLoader {
    Arc::new(move |path: &Path| {
        let cfg = config.get();
        let transcriber = LocalTranscriber::load_and_warmup(path, &cfg.language)?;
        Ok(Arc::new(transcriber) as Arc<dyn Transcriber>)
    })
}

/// Log an actionable warning when Accessibility is missing (Cmd+V would be blocked).
pub fn warn_if_accessibility_missing() {
    if !is_accessibility_trusted() {
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "ptt-bridge".to_string());
        warn!(
            "macOS Accessibility permission is NOT granted for '{exe}'. \
             Cmd+V pasting will be blocked until you enable it in \
             System Settings -> Privacy & Security -> Accessibility."
        );
    }
}

/// Publish the Accessibility state now and whenever it changes.
pub async fn watch_accessibility(sink: EventSink) {
    let mut last = None;
    loop {
        let trusted = is_accessibility_trusted();
        if last != Some(trusted) {
            if last.is_some() {
                info!(
                    "macOS Accessibility permission is now {}",
                    if trusted { "granted" } else { "revoked" }
                );
            }
            sink.emit(BridgeEvent::AccessibilityTrusted(trusted));
            last = Some(trusted);
        }
        tokio::time::sleep(ACCESSIBILITY_POLL).await;
    }
}

/// Forward `config.toml` status (invalid file, restart required) as events.
pub async fn forward_settings_status(store: Arc<SettingsStore>, sink: EventSink) {
    let mut status = store.status();
    loop {
        let current = status.borrow_and_update().clone();
        sink.emit(BridgeEvent::Settings(current));
        if status.changed().await.is_err() {
            break;
        }
    }
}

/// Resolve on Ctrl-C or SIGTERM.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        } else {
            std::future::pending::<()>().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
