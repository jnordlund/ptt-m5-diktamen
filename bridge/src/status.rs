//! Status events the Bridge runtime publishes for the Status Menu.

use crate::protocol::{BridgeMessage, EmptyReason, ErrorCode};
use crate::settings::SettingsStatus;
use std::net::SocketAddr;
use tokio::sync::mpsc;

/// Something the Status Menu may want to show.
#[derive(Debug, Clone, PartialEq)]
pub enum BridgeEvent {
    HandsetConnected {
        peer: SocketAddr,
    },
    HandsetDisconnected {
        peer: SocketAddr,
    },
    /// Battery percentage reported in a Handset `start` message.
    Battery {
        pct: u8,
    },
    SessionStarted {
        session_id: u64,
    },
    SessionFinished {
        session_id: u64,
        outcome: SessionOutcome,
    },
    ModelLoaded {
        name: String,
    },
    /// The Bridge could not start (model load, port in use, ...).
    StartupFailed {
        message: String,
    },
    AccessibilityTrusted(bool),
    Settings(SettingsStatus),
}

/// How a Dictation Session ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SessionOutcome {
    Transcribed { latency_ms: u64 },
    Empty(EmptyReason),
    Cancelled,
    Failed(ErrorCode),
}

impl SessionOutcome {
    /// The outcome described by the worker's reply to the Handset.
    pub fn from_reply(reply: &BridgeMessage) -> Option<Self> {
        match reply {
            BridgeMessage::Result { latency_ms, .. } => Some(Self::Transcribed {
                latency_ms: *latency_ms,
            }),
            BridgeMessage::Empty { reason, .. } => Some(Self::Empty(*reason)),
            BridgeMessage::Error { code, .. } => Some(Self::Failed(*code)),
            BridgeMessage::Hello { .. } => None,
        }
    }
}

/// Optional event channel; the headless Bridge runs without one.
#[derive(Debug, Clone, Default)]
pub struct EventSink(Option<mpsc::UnboundedSender<BridgeEvent>>);

impl EventSink {
    pub fn new(tx: mpsc::UnboundedSender<BridgeEvent>) -> Self {
        Self(Some(tx))
    }

    pub fn emit(&self, event: BridgeEvent) {
        if let Some(tx) = &self.0 {
            let _ = tx.send(event);
        }
    }
}

/// Which menu bar icon to show.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusIcon {
    Ready,
    Session,
    LoadingModel,
    NeedsAttention,
}

/// A Status Menu action, carried as the `NSMenuItem` tag.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MenuAction {
    GrantAccessibility,
    ShowLog,
    Restart,
    Quit,
}

impl MenuAction {
    const ALL: [MenuAction; 4] = [
        MenuAction::GrantAccessibility,
        MenuAction::ShowLog,
        MenuAction::Restart,
        MenuAction::Quit,
    ];

    /// Non-zero tag (0 is AppKit's default for untagged items).
    pub fn tag(self) -> isize {
        Self::ALL.iter().position(|a| *a == self).expect("listed") as isize + 1
    }

    pub fn from_tag(tag: isize) -> Option<Self> {
        usize::try_from(tag - 1)
            .ok()
            .and_then(|i| Self::ALL.get(i).copied())
    }
}

/// One row of the Status Menu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MenuEntry {
    /// Read-only text (rendered disabled).
    Info(String),
    Action {
        title: String,
        action: MenuAction,
    },
    Separator,
}

/// Longest error text shown in a single menu row.
const MAX_MESSAGE_CHARS: usize = 80;

/// What the Status Menu shows, folded from [`BridgeEvent`]s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusModel {
    pub handset: Option<SocketAddr>,
    pub battery_pct: Option<u8>,
    pub model: Option<String>,
    pub last_latency_ms: Option<u64>,
    pub active_session: Option<u64>,
    pub accessibility_trusted: bool,
    pub startup_error: Option<String>,
    pub settings: SettingsStatus,
}

impl Default for StatusModel {
    fn default() -> Self {
        Self {
            handset: None,
            battery_pct: None,
            model: None,
            last_latency_ms: None,
            active_session: None,
            // Assume trusted until the first check says otherwise, so the
            // icon does not flash "needs attention" at launch.
            accessibility_trusted: true,
            startup_error: None,
            settings: SettingsStatus::default(),
        }
    }
}

impl StatusModel {
    pub fn apply(&mut self, event: &BridgeEvent) {
        match event {
            BridgeEvent::HandsetConnected { peer } => self.handset = Some(*peer),
            BridgeEvent::HandsetDisconnected { peer } => {
                // A replaced connection disconnects after its successor connected.
                if self.handset == Some(*peer) {
                    self.handset = None;
                    self.active_session = None;
                }
            }
            BridgeEvent::Battery { pct } => self.battery_pct = Some(*pct),
            BridgeEvent::SessionStarted { session_id } => self.active_session = Some(*session_id),
            BridgeEvent::SessionFinished {
                session_id,
                outcome,
            } => {
                if self.active_session == Some(*session_id) {
                    self.active_session = None;
                }
                if let SessionOutcome::Transcribed { latency_ms } = outcome {
                    self.last_latency_ms = Some(*latency_ms);
                }
            }
            BridgeEvent::ModelLoaded { name } => self.model = Some(name.clone()),
            BridgeEvent::StartupFailed { message } => self.startup_error = Some(message.clone()),
            BridgeEvent::AccessibilityTrusted(trusted) => self.accessibility_trusted = *trusted,
            BridgeEvent::Settings(status) => self.settings = status.clone(),
        }
    }

    pub fn icon(&self) -> StatusIcon {
        if !self.accessibility_trusted
            || self.startup_error.is_some()
            || self.settings.error.is_some()
        {
            StatusIcon::NeedsAttention
        } else if self.model.is_none() {
            StatusIcon::LoadingModel
        } else if self.active_session.is_some() {
            StatusIcon::Session
        } else {
            StatusIcon::Ready
        }
    }

    pub fn menu(&self) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        if !self.accessibility_trusted {
            entries.push(MenuEntry::Action {
                title: "⚠ Ge behörighet för Hjälpmedel…".into(),
                action: MenuAction::GrantAccessibility,
            });
        }
        if let Some(err) = &self.startup_error {
            entries.push(MenuEntry::Info(format!(
                "⚠ Bridge kunde inte starta: {}",
                one_line(err)
            )));
        }
        if let Some(err) = &self.settings.error {
            entries.push(MenuEntry::Info(format!("⚠ config.toml: {}", one_line(err))));
        }
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }

        entries.push(MenuEntry::Info(self.handset_row()));
        entries.push(MenuEntry::Info(self.model_row()));
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::Action {
            title: "Visa logg…".into(),
            action: MenuAction::ShowLog,
        });
        if self.settings.restart_required {
            entries.push(MenuEntry::Info(
                "Starta om för att tillämpa ändringar".into(),
            ));
        }
        entries.push(MenuEntry::Action {
            title: "Starta om Bridge".into(),
            action: MenuAction::Restart,
        });
        entries.push(MenuEntry::Action {
            title: "Avsluta PTT Bridge".into(),
            action: MenuAction::Quit,
        });
        entries
    }

    fn handset_row(&self) -> String {
        match self.handset {
            None => "○ Handset frånkopplad".into(),
            Some(peer) => {
                let mut row = format!("● Handset ansluten · {}", peer.ip());
                if let Some(pct) = self.battery_pct {
                    row.push_str(&format!(" · 🔋 {pct} %"));
                }
                row
            }
        }
    }

    fn model_row(&self) -> String {
        match (&self.model, &self.startup_error) {
            (Some(name), _) => match self.last_latency_ms {
                Some(ms) => format!("Modell: {name} · senast {ms} ms"),
                None => format!("Modell: {name}"),
            },
            (None, None) => "Modell: laddar…".into(),
            (None, Some(_)) => "Modell: ej laddad".into(),
        }
    }
}

/// First line of `msg`, cut to [`MAX_MESSAGE_CHARS`] with an ellipsis.
fn one_line(msg: &str) -> String {
    let first = msg.lines().next().unwrap_or_default().trim();
    if first.chars().count() <= MAX_MESSAGE_CHARS {
        first.to_string()
    } else {
        let cut: String = first.chars().take(MAX_MESSAGE_CHARS - 1).collect();
        format!("{cut}…")
    }
}
