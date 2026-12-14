//! Status events the Bridge runtime publishes for the Status Menu.

use crate::config::{Config, InputGain, AUTO_LANGUAGE};
use crate::model::ModelEntry;
use crate::protocol::{BridgeMessage, EmptyReason, ErrorCode};
use crate::settings::{Setting, SettingsStatus};
use crate::transcriber::Transcriber;
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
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
    /// A model is loading; any previous model keeps serving meanwhile.
    ModelLoading {
        name: String,
        path: PathBuf,
    },
    ModelLoaded {
        name: String,
        path: PathBuf,
        vocabulary_supported: bool,
    },
    /// A model swap failed; the previous model keeps serving.
    ModelLoadFailed {
        name: String,
        path: PathBuf,
        message: String,
    },
    /// The Bridge could not start (model load, port in use, ...).
    StartupFailed {
        message: String,
    },
    AccessibilityTrusted(bool),
    Settings(SettingsStatus),
    /// Dictation is paused: listener closed and mDNS withdrawn.
    Paused(bool),
    /// Un-pausing failed (e.g. the port is taken); dictation stays paused.
    ResumeFailed {
        message: String,
    },
}

impl BridgeEvent {
    /// `ModelLoaded` for the model now serving Dictation Sessions.
    pub fn model_loaded(path: &Path, transcriber: &dyn Transcriber) -> Self {
        Self::ModelLoaded {
            name: transcriber.model_name().to_string(),
            path: path.to_path_buf(),
            vocabulary_supported: transcriber.supports_vocabulary(),
        }
    }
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
    Paused,
    NeedsAttention,
}

/// What a Status Menu item does when chosen.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuAction {
    GrantAccessibility,
    ShowLog,
    Restart,
    Quit,
    /// Persist one setting to `config.toml`; applies to the next Dictation Session.
    Set(Setting),
    /// Hot-swap to the model at this path.
    SwapModel(PathBuf),
    /// Pick a model file with an open panel, then hot-swap to it.
    ChooseModelFile,
    OpenConfig,
    SetPaused(bool),
    CopyAuthToken,
    /// Register or unregister the installed app as a login item.
    SetLaunchAtLogin(bool),
    /// Open Login Items in System Settings, where macOS asks for approval.
    OpenLoginItemsSettings,
}

/// Whether the installed app starts at login (`SMAppService.mainApp.status`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginItem {
    Enabled,
    Disabled,
    /// Registered, but the user has not approved it in System Settings yet.
    RequiresApproval,
}

/// One clickable or read-only row. Items without an action render disabled.
#[derive(Debug, Clone, PartialEq)]
pub struct MenuItem {
    pub title: String,
    pub action: Option<MenuAction>,
    pub checked: bool,
}

/// One row of the Status Menu.
#[derive(Debug, Clone, PartialEq)]
pub enum MenuEntry {
    Item(MenuItem),
    Submenu {
        title: String,
        entries: Vec<MenuEntry>,
    },
    Separator,
}

impl MenuEntry {
    /// A read-only (disabled) row.
    pub fn info(title: impl Into<String>) -> Self {
        Self::Item(MenuItem {
            title: title.into(),
            action: None,
            checked: false,
        })
    }

    pub fn action(title: impl Into<String>, action: MenuAction) -> Self {
        Self::Item(MenuItem {
            title: title.into(),
            action: Some(action),
            checked: false,
        })
    }

    fn checked(mut self, checked: bool) -> Self {
        if let Self::Item(item) = &mut self {
            item.checked = checked;
        }
        self
    }

    fn submenu(title: &str, entries: Vec<MenuEntry>) -> Self {
        Self::Submenu {
            title: title.into(),
            entries,
        }
    }
}

/// The settings the Status Menu shows; read from the settings store whenever
/// the menu is rebuilt, so hand edits of `config.toml` show up.
#[derive(Debug, Clone, Copy)]
pub struct MenuSettings<'a> {
    pub config: &'a Config,
    /// Models next to the active one (see `model::list_models`).
    pub models: &'a [ModelEntry],
}

/// Longest error text shown in a single menu row.
const MAX_MESSAGE_CHARS: usize = 80;

const GAIN_CHOICES: [(&str, InputGain); 5] = [
    ("Av", InputGain::Off),
    ("+6 dB", InputGain::Plus6Db),
    ("+12 dB", InputGain::Plus12Db),
    ("+18 dB", InputGain::Plus18Db),
    ("Auto", InputGain::Auto),
];

/// Silence Gate presets (`spec.md` §8–9).
const SENSITIVITY_CHOICES: [(&str, f32); 3] = [("Låg", 0.06), ("Normal", 0.04), ("Hög", 0.035)];

const LANGUAGE_CHOICES: [(&str, &str); 2] = [("Svenska", "sv"), ("Automatiskt", AUTO_LANGUAGE)];

/// What the Status Menu shows, folded from [`BridgeEvent`]s.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StatusModel {
    pub handset: Option<SocketAddr>,
    pub battery_pct: Option<u8>,
    pub model: Option<String>,
    /// The file the serving model was loaded from.
    pub model_path: Option<PathBuf>,
    /// Whether the serving model accepts `vocabulary`.
    pub vocabulary_supported: bool,
    /// The name and file of a model being loaded (hot-swap).
    pub loading_model: Option<(String, PathBuf)>,
    /// The last failed model swap, until the next load attempt.
    pub model_error: Option<String>,
    pub last_latency_ms: Option<u64>,
    pub active_session: Option<u64>,
    pub accessibility_trusted: bool,
    pub startup_error: Option<String>,
    pub settings: SettingsStatus,
    pub paused: bool,
    /// Why the last un-pause failed, until pause is toggled again.
    pub resume_error: Option<String>,
    /// `None` unless running as the installed app; set by the UI before rendering.
    pub login_item: Option<LoginItem>,
}

impl Default for StatusModel {
    fn default() -> Self {
        Self {
            handset: None,
            battery_pct: None,
            model: None,
            model_path: None,
            vocabulary_supported: false,
            loading_model: None,
            model_error: None,
            last_latency_ms: None,
            active_session: None,
            // Assume trusted until the first check says otherwise, so the
            // icon does not flash "needs attention" at launch.
            accessibility_trusted: true,
            startup_error: None,
            settings: SettingsStatus::default(),
            paused: false,
            resume_error: None,
            login_item: None,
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
            BridgeEvent::ModelLoading { name, path } => {
                self.loading_model = Some((name.clone(), path.clone()));
                self.model_error = None;
            }
            BridgeEvent::ModelLoaded {
                name,
                path,
                vocabulary_supported,
            } => {
                self.model = Some(name.clone());
                self.model_path = Some(path.clone());
                self.vocabulary_supported = *vocabulary_supported;
                self.loading_model = None;
                self.model_error = None;
            }
            BridgeEvent::ModelLoadFailed { name, message, .. } => {
                self.loading_model = None;
                self.model_error = Some(format!("{name}: {message}"));
            }
            BridgeEvent::StartupFailed { message } => self.startup_error = Some(message.clone()),
            BridgeEvent::AccessibilityTrusted(trusted) => self.accessibility_trusted = *trusted,
            BridgeEvent::Settings(status) => self.settings = status.clone(),
            BridgeEvent::Paused(paused) => {
                self.paused = *paused;
                self.resume_error = None;
                if *paused {
                    self.handset = None;
                    self.active_session = None;
                }
            }
            BridgeEvent::ResumeFailed { message } => self.resume_error = Some(message.clone()),
        }
    }

    pub fn icon(&self) -> StatusIcon {
        if !self.accessibility_trusted
            || self.startup_error.is_some()
            || self.settings.error.is_some()
            || self.model_error.is_some()
            || self.resume_error.is_some()
        {
            StatusIcon::NeedsAttention
        } else if self.paused {
            StatusIcon::Paused
        } else if self.model.is_none() {
            StatusIcon::LoadingModel
        } else if self.active_session.is_some() {
            StatusIcon::Session
        } else if self.loading_model.is_some() {
            StatusIcon::LoadingModel
        } else {
            StatusIcon::Ready
        }
    }

    /// The full Status Menu. Without `settings` (no settings store) only the
    /// status rows and the fixed actions are shown.
    pub fn menu(&self, settings: Option<MenuSettings>) -> Vec<MenuEntry> {
        let mut entries = Vec::new();
        if !self.accessibility_trusted {
            entries.push(MenuEntry::action(
                "⚠ Ge behörighet för Hjälpmedel…",
                MenuAction::GrantAccessibility,
            ));
        }
        if let Some(err) = &self.startup_error {
            entries.push(MenuEntry::info(format!(
                "⚠ Bridge kunde inte starta: {}",
                one_line(err)
            )));
        }
        if let Some(err) = &self.model_error {
            entries.push(MenuEntry::info(format!(
                "⚠ Kunde inte byta modell: {}",
                one_line(err)
            )));
        }
        if let Some(err) = &self.resume_error {
            entries.push(MenuEntry::info(format!(
                "⚠ Kunde inte återuppta diktering: {}",
                one_line(err)
            )));
        }
        if let Some(err) = &self.settings.error {
            entries.push(MenuEntry::info(format!("⚠ config.toml: {}", one_line(err))));
        }
        if !entries.is_empty() {
            entries.push(MenuEntry::Separator);
        }

        entries.push(MenuEntry::info(self.handset_row()));
        entries.push(MenuEntry::info(self.model_row()));
        entries.push(MenuEntry::Separator);

        if let Some(settings) = settings {
            let cfg = settings.config;
            entries.push(MenuEntry::submenu("Förstärkning", gain_menu(cfg)));
            entries.push(MenuEntry::submenu("Känslighet", sensitivity_menu(cfg)));
            entries.push(MenuEntry::submenu(
                "Modell",
                self.model_menu(settings.models),
            ));
            entries.push(MenuEntry::submenu("Språk", language_menu(cfg)));
            entries.push(
                MenuEntry::action(
                    "Avslutande mellanslag",
                    MenuAction::Set(Setting::TrailingSpace(!cfg.trailing_space)),
                )
                .checked(cfg.trailing_space),
            );
            entries.push(self.vocabulary_row(cfg));
            entries.push(MenuEntry::Separator);
            entries.push(
                MenuEntry::action("Pausa diktering", MenuAction::SetPaused(!self.paused))
                    .checked(self.paused),
            );
        }
        if let Some(login_item) = self.login_item {
            entries.push(login_item_row(login_item));
        }
        if settings.is_some() || self.login_item.is_some() {
            entries.push(MenuEntry::Separator);
        }
        if settings.is_some() {
            entries.push(MenuEntry::action(
                "Kopiera auth-token",
                MenuAction::CopyAuthToken,
            ));
            entries.push(MenuEntry::action(
                "Öppna config.toml…",
                MenuAction::OpenConfig,
            ));
        }

        entries.push(MenuEntry::action("Visa logg…", MenuAction::ShowLog));
        if self.settings.restart_required {
            entries.push(MenuEntry::info("Starta om för att tillämpa ändringar"));
        }
        entries.push(MenuEntry::action("Starta om Bridge", MenuAction::Restart));
        entries.push(MenuEntry::action("Avsluta PTT Bridge", MenuAction::Quit));
        entries
    }

    fn handset_row(&self) -> String {
        if self.paused {
            return "○ Diktering pausad".into();
        }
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
        let mut row = match (&self.model, &self.startup_error) {
            (Some(name), _) => match self.last_latency_ms {
                Some(ms) => format!("Modell: {name} · senast {ms} ms"),
                None => format!("Modell: {name}"),
            },
            (None, None) => "Modell: laddar…".into(),
            (None, Some(_)) => "Modell: ej laddad".into(),
        };
        if let (Some(_), Some((next, _))) = (&self.model, &self.loading_model) {
            row.push_str(&format!(" · laddar {next}…"));
        }
        row
    }

    fn model_menu(&self, models: &[ModelEntry]) -> Vec<MenuEntry> {
        let loading_row = |name: &str| MenuEntry::info(format!("Laddar {name}…"));
        let mut entries = Vec::new();
        let loading = self.loading_model.as_ref();
        if let Some((name, path)) = loading {
            if !models.iter().any(|m| m.path == *path) {
                entries.push(loading_row(name));
            }
        }
        for model in models {
            entries.push(if loading.is_some_and(|(_, path)| *path == model.path) {
                loading_row(&model.name)
            } else {
                MenuEntry::action(&model.name, MenuAction::SwapModel(model.path.clone()))
                    .checked(model.active)
            });
        }
        if let Some(err) = &self.model_error {
            entries.push(MenuEntry::info(format!("⚠ {}", one_line(err))));
        }
        entries.push(MenuEntry::Separator);
        entries.push(MenuEntry::action("Välj fil…", MenuAction::ChooseModelFile));
        entries
    }

    fn vocabulary_row(&self, cfg: &Config) -> MenuEntry {
        match (&self.model, self.vocabulary_supported) {
            (Some(model), false) => MenuEntry::info(format!("Ordlista: stöds inte av {model}")),
            _ => {
                let n = cfg.vocabulary.len();
                let terms = if n == 1 { "term" } else { "termer" };
                MenuEntry::action(format!("Ordlista: {n} {terms}…"), MenuAction::OpenConfig)
            }
        }
    }
}

fn gain_menu(cfg: &Config) -> Vec<MenuEntry> {
    choice_menu(
        &GAIN_CHOICES,
        |gain| cfg.input_gain == gain,
        Setting::InputGain,
        cfg.input_gain.as_str(),
    )
}

fn sensitivity_menu(cfg: &Config) -> Vec<MenuEntry> {
    choice_menu(
        &SENSITIVITY_CHOICES,
        |rms| (cfg.min_rms - rms).abs() < 1e-6,
        Setting::MinRms,
        &cfg.min_rms.to_string(),
    )
}

fn language_menu(cfg: &Config) -> Vec<MenuEntry> {
    choice_menu(
        &LANGUAGE_CHOICES,
        |lang| cfg.language.eq_ignore_ascii_case(lang),
        |lang| Setting::Language(lang.into()),
        &cfg.language,
    )
}

/// Radio items for `choices`, plus a checked, disabled "Eget (x)" row when the
/// file holds a value that none of them matches.
fn choice_menu<T: Copy>(
    choices: &[(&str, T)],
    is_current: impl Fn(T) -> bool,
    setting: impl Fn(T) -> Setting,
    current: &str,
) -> Vec<MenuEntry> {
    let mut entries: Vec<MenuEntry> = choices
        .iter()
        .map(|&(title, value)| {
            MenuEntry::action(title, MenuAction::Set(setting(value))).checked(is_current(value))
        })
        .collect();
    if !choices.iter().any(|&(_, value)| is_current(value)) {
        entries.push(MenuEntry::info(format!("Eget ({current})")).checked(true));
    }
    entries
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

fn login_item_row(login_item: LoginItem) -> MenuEntry {
    match login_item {
        LoginItem::Enabled => {
            MenuEntry::action("Starta vid inloggning", MenuAction::SetLaunchAtLogin(false))
                .checked(true)
        }
        LoginItem::Disabled => {
            MenuEntry::action("Starta vid inloggning", MenuAction::SetLaunchAtLogin(true))
        }
        LoginItem::RequiresApproval => MenuEntry::action(
            "Starta vid inloggning: godkänn i Systeminställningar…",
            MenuAction::OpenLoginItemsSettings,
        ),
    }
}
