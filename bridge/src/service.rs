//! Bridge lifecycle shared by the headless CLI and the menu bar app.

use crate::mdns::MdnsAdvertiser;
use crate::paster::{default_paster, is_accessibility_trusted};
use crate::settings::SettingsStore;
use crate::status::{BridgeEvent, EventSink};
use crate::transcriber::{PianissimoTranscriber, Transcriber};
use crate::ws::{Bridge, BridgeHandle};
use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::mpsc;
use tracing::{info, warn};

pub type ServiceError = Box<dyn std::error::Error + Send + Sync>;

/// How often the Accessibility (TCC) grant is re-checked.
pub const ACCESSIBILITY_POLL: Duration = Duration::from_secs(5);

/// A started Bridge: WebSocket listener, worker and mDNS advertisement.
pub struct RunningBridge {
    handle: BridgeHandle,
    mdns: MdnsAdvertiser,
    local_addr: SocketAddr,
}

impl RunningBridge {
    /// Load and warm up the model, bind the listener and advertise over mDNS.
    pub async fn start(
        store: &SettingsStore,
        events: Option<mpsc::UnboundedSender<BridgeEvent>>,
    ) -> Result<Self, ServiceError> {
        let config = store.current();
        let sink = events.clone().map(EventSink::new).unwrap_or_default();

        let load_cfg = Arc::clone(&config);
        let transcriber =
            tokio::task::spawn_blocking(move || PianissimoTranscriber::load_and_warmup(&load_cfg))
                .await??;
        sink.emit(BridgeEvent::ModelLoaded {
            name: transcriber.model_name().to_string(),
        });

        let paster = default_paster(Duration::from_millis(config.restore_delay_ms));
        let mut bridge = Bridge::bind(store.live(), Arc::new(transcriber), paster).await?;
        if let Some(tx) = events {
            bridge = bridge.with_events(tx);
        }
        let local_addr = bridge.local_addr();
        info!("Bridge WebSocket listening on ws://{local_addr}/ws");

        let mdns = MdnsAdvertiser::start(local_addr.port())?;
        let handle = bridge.spawn();
        Ok(Self {
            handle,
            mdns,
            local_addr,
        })
    }

    pub fn local_addr(&self) -> SocketAddr {
        self.local_addr
    }

    /// Withdraw mDNS first so the Handset stops finding us, then close the listener.
    pub async fn shutdown(self) {
        self.mdns.shutdown();
        self.handle.shutdown().await;
    }
}

/// Log an actionable warning when Accessibility is missing (Cmd+V would be blocked).
pub fn warn_if_accessibility_missing() -> bool {
    let trusted = is_accessibility_trusted();
    if !trusted {
        let exe = std::env::current_exe()
            .map(|p| p.display().to_string())
            .unwrap_or_else(|_| "ptt-bridge".to_string());
        warn!(
            "macOS Accessibility permission is NOT granted for '{exe}'. \
             Cmd+V pasting will be blocked until you enable it in \
             System Settings -> Privacy & Security -> Accessibility."
        );
    }
    trusted
}

/// Publish the Accessibility state now and whenever it changes.
pub async fn watch_accessibility(sink: EventSink) {
    let mut last = None;
    loop {
        let trusted = is_accessibility_trusted();
        if last != Some(trusted) {
            if last.is_some() {
                info!("macOS Accessibility permission is now {}", if trusted { "granted" } else { "revoked" });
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
