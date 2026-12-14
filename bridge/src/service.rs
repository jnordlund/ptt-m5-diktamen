//! Bridge lifecycle shared by the headless CLI and the menu bar app.

use crate::mdns::MdnsAdvertiser;
use crate::model::{ModelLoader, ModelManager};
use crate::paster::{default_paster, is_accessibility_trusted, Paster};
use crate::settings::{LiveConfig, SettingsStore};
use crate::status::{BridgeEvent, EventSink};
use crate::transcriber::{LocalTranscriber, Transcriber};
use crate::ws::{Bridge, BridgeHandle};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{info, warn};

pub type ServiceError = Box<dyn std::error::Error + Send + Sync>;

/// How often the Accessibility (TCC) grant is re-checked.
pub const ACCESSIBILITY_POLL: Duration = Duration::from_secs(5);

/// A started Bridge: model hot-swap, plus (unless paused) the WebSocket
/// listener, worker and mDNS advertisement.
pub struct RunningBridge {
    store: Arc<SettingsStore>,
    events: Option<mpsc::UnboundedSender<BridgeEvent>>,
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
    /// Withdraw mDNS first so the Handset stops finding us, then close the listener.
    async fn shutdown(self) {
        self.mdns.shutdown();
        self.handle.shutdown().await;
    }
}

impl RunningBridge {
    /// Load and warm up the model, bind the listener and advertise over mDNS.
    pub async fn start(
        store: &Arc<SettingsStore>,
        events: Option<mpsc::UnboundedSender<BridgeEvent>>,
    ) -> Result<Self, ServiceError> {
        let config = store.current();
        let sink = events.clone().map(EventSink::new).unwrap_or_default();

        let loader = local_model_loader(store.live());
        let model_path = config.model_path.clone();
        let load = Arc::clone(&loader);
        let transcriber = tokio::task::spawn_blocking(move || load(&model_path)).await??;
        sink.emit(BridgeEvent::model_loaded(
            &config.model_path,
            transcriber.as_ref(),
        ));
        let models = ModelManager::start(
            transcriber,
            config.model_path.clone(),
            Arc::clone(store),
            loader,
            sink,
        );

        let mut bridge = Self {
            store: Arc::clone(store),
            events,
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

    pub fn is_paused(&self) -> bool {
        self.listener.is_none()
    }

    /// Pause: close the listener and withdraw mDNS, so the Handset shows
    /// offline. Resume: bind and advertise again. The model stays loaded.
    pub async fn set_paused(&mut self, paused: bool) -> Result<(), ServiceError> {
        if paused == self.is_paused() {
            return Ok(());
        }
        if paused {
            if let Some(listener) = self.listener.take() {
                info!("Pausing dictation");
                listener.shutdown().await;
            }
        } else {
            info!("Resuming dictation");
            self.listener = Some(self.listen().await?);
        }
        if let Some(tx) = &self.events {
            let _ = tx.send(BridgeEvent::Paused(paused));
        }
        Ok(())
    }

    pub async fn shutdown(self) {
        drop(self.models);
        if let Some(listener) = self.listener {
            listener.shutdown().await;
        }
    }
}

/// Loads `transcribe-cpp` models, warming up with the current language hint.
fn local_model_loader(config: LiveConfig) -> ModelLoader {
    Arc::new(move |path: &Path| {
        let cfg = config.get();
        let transcriber = LocalTranscriber::load_and_warmup(path, cfg.language_hint())?;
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
