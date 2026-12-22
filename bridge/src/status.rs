//! Status events the Bridge runtime publishes for the Status Menu.

use crate::config::{Config, InputGain, AUTO_LANGUAGE};
use crate::languages::language_name;
use crate::model::ModelEntry;
use crate::protocol::{BridgeMessage, EmptyReason, ErrorCode};
use crate::settings::{Setting, SettingsStatus};
use crate::transcriber::{LanguageSupport, Transcriber};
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
        /// `None` when the model does not report its languages.
        languages: Option<LanguageSupport>,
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
            languages: transcriber.language_support().cloned(),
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
    ("Off", InputGain::Off),
    ("+6 dB", InputGain::Plus6Db),
    ("+12 dB", InputGain::Plus12Db),
    ("+18 dB", InputGain::Plus18Db),
    ("Auto", InputGain::Auto),
];

/// Silence Gate presets (`spec.md` §8–9).
const SENSITIVITY_CHOICES: [(&str, f32); 3] = [("Low", 0.06), ("Normal", 0.04), ("High", 0.035)];

/// The Language submenu while the serving model's languages are unknown.
const LANGUAGE_CHOICES: [(&str, &str); 2] = [("Swedish", "sv"), ("Auto-Detect", AUTO_LANGUAGE)];
/// Languages listed at the top of the Language submenu when the model has them;
/// the rest go under "More Languages".
const TOP_LANGUAGES: [&str; 2] = ["sv", "en"];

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
    /// The serving model's languages; `None` until known.
    pub model_languages: Option<LanguageSupport>,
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
            model_languages: None,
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
                // After a failed start, a new model means a new attempt.
                self.startup_error = None;
            }
            BridgeEvent::ModelLoaded {
                name,
                path,
                vocabulary_supported,
                languages,
            } => {
                self.model = Some(name.clone());
                self.model_path = Some(path.clone());
                self.vocabulary_supported = *vocabulary_supported;
                self.model_languages = languages.clone();
                self.loading_model = None;
                self.model_error = None;
            }
            BridgeEvent::ModelLoadFailed { name, message, .. } => {
                self.loading_model = None;
                self.model_error = Some(format!("{name}: {message}"));
            }
            BridgeEvent::StartupFailed { message } => {
                self.loading_model = None;
                self.startup_error = Some(message.clone());
            }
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

    /// Show the Ready icon dimmed (menu bar "disabled" look) while no Handset is
    /// connected: it is asleep or out of range, so there is nothing to dictate from.
    /// Badged icons (loading, paused, needs attention) always stay at full strength.
    pub fn dim_icon(&self) -> bool {
        self.icon() == StatusIcon::Ready && self.handset.is_none()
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
                "⚠ Grant Accessibility Access…",
                MenuAction::GrantAccessibility,
            ));
        }
        if let Some(err) = &self.startup_error {
            entries.push(MenuEntry::info(format!(
                "⚠ Bridge could not start: {}",
                one_line(err)
            )));
        }
        if let Some(err) = &self.model_error {
            entries.push(MenuEntry::info(format!(
                "⚠ Could not switch model: {}",
                one_line(err)
            )));
        }
        if let Some(err) = &self.resume_error {
            entries.push(MenuEntry::info(format!(
                "⚠ Could not resume dictation: {}",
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
            entries.push(MenuEntry::submenu("Input Gain", gain_menu(cfg)));
            entries.push(MenuEntry::submenu("Sensitivity", sensitivity_menu(cfg)));
            entries.push(MenuEntry::submenu(
                "Model",
                self.model_menu(settings.models),
            ));
            entries.push(MenuEntry::submenu("Language", self.language_menu(cfg)));
            entries.push(
                MenuEntry::action(
                    "Trailing Space",
                    MenuAction::Set(Setting::TrailingSpace(!cfg.trailing_space)),
                )
                .checked(cfg.trailing_space),
            );
            entries.push(self.vocabulary_row(cfg));
            entries.push(MenuEntry::Separator);
            entries.push(
                MenuEntry::action("Pause Dictation", MenuAction::SetPaused(!self.paused))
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
                "Copy Auth Token",
                MenuAction::CopyAuthToken,
            ));
            entries.push(MenuEntry::action(
                "Open config.toml…",
                MenuAction::OpenConfig,
            ));
        }

        entries.push(MenuEntry::action("Show Log…", MenuAction::ShowLog));
        if self.settings.restart_required {
            entries.push(MenuEntry::info("Restart to apply changes"));
        }
        entries.push(MenuEntry::action("Restart Bridge", MenuAction::Restart));
        entries.push(MenuEntry::action("Quit PTT Bridge", MenuAction::Quit));
        entries
    }

    fn handset_row(&self) -> String {
        if self.paused {
            return "○ Dictation paused".into();
        }
        match self.handset {
            None => "○ Handset disconnected".into(),
            Some(peer) => {
                let mut row = format!("● Handset connected · {}", peer.ip());
                if let Some(pct) = self.battery_pct {
                    row.push_str(&format!(" · 🔋 {pct}%"));
                }
                row
            }
        }
    }

    fn model_row(&self) -> String {
        let mut row = match (&self.model, &self.startup_error) {
            (Some(name), _) => match self.last_latency_ms {
                Some(ms) => format!("Model: {name} · last {ms} ms"),
                None => format!("Model: {name}"),
            },
            (None, None) => "Model: loading…".into(),
            (None, Some(_)) => "Model: not loaded".into(),
        };
        if let (Some(_), Some((next, _))) = (&self.model, &self.loading_model) {
            row.push_str(&format!(" · loading {next}…"));
        }
        row
    }

    fn model_menu(&self, models: &[ModelEntry]) -> Vec<MenuEntry> {
        let loading_row = |name: &str| MenuEntry::info(format!("Loading {name}…"));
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
        entries.push(MenuEntry::action(
            "Choose File…",
            MenuAction::ChooseModelFile,
        ));
        entries
    }

    /// The serving model's languages: Swedish and English first, then
    /// Auto-Detect if the model detects languages, then the rest under "More
    /// Languages". A configured language the model lacks shows as a checked,
    /// disabled "(not supported by …)" row.
    fn language_menu(&self, cfg: &Config) -> Vec<MenuEntry> {
        let Some(support) = &self.model_languages else {
            return choice_menu(
                &LANGUAGE_CHOICES,
                |lang| cfg.language.eq_ignore_ascii_case(lang),
                |lang| Setting::Language(lang.into()),
                &cfg.language,
            );
        };
        let is_current = |code: &str| cfg.language.eq_ignore_ascii_case(code);
        let choice = |code: &str, title: &str| {
            MenuEntry::action(title, MenuAction::Set(Setting::Language(code.into())))
                .checked(is_current(code))
        };

        let mut entries: Vec<MenuEntry> = TOP_LANGUAGES
            .iter()
            .filter(|code| support.supports(code))
            .map(|code| choice(code, language_name(code).unwrap_or(code)))
            .collect();
        if support.detects_language {
            entries.push(choice(AUTO_LANGUAGE, "Auto-Detect"));
        }

        let auto = is_current(AUTO_LANGUAGE);
        if (auto && !support.detects_language) || (!auto && !support.supports(&cfg.language)) {
            let title = if auto {
                "Auto-Detect"
            } else {
                language_name(&cfg.language).unwrap_or(&cfg.language)
            };
            let model = self.model.as_deref().unwrap_or("this model");
            entries
                .push(MenuEntry::info(format!("{title} (not supported by {model})")).checked(true));
        }

        let mut more: Vec<(&str, &str)> = support
            .languages
            .iter()
            .filter(|code| {
                !TOP_LANGUAGES
                    .iter()
                    .any(|top| top.eq_ignore_ascii_case(code))
            })
            .map(|code| (code.as_str(), language_name(code).unwrap_or(code)))
            .collect();
        more.sort_by_key(|&(_, name)| name.to_lowercase());
        if !more.is_empty() {
            entries.push(MenuEntry::Separator);
            entries.push(MenuEntry::submenu(
                "More Languages",
                more.into_iter()
                    .map(|(code, name)| choice(code, name))
                    .collect(),
            ));
        }
        entries
    }

    fn vocabulary_row(&self, cfg: &Config) -> MenuEntry {
        match (&self.model, self.vocabulary_supported) {
            (Some(model), false) => {
                MenuEntry::info(format!("Vocabulary: not supported by {model}"))
            }
            _ => {
                let n = cfg.vocabulary.len();
                let terms = if n == 1 { "term" } else { "terms" };
                MenuEntry::action(format!("Vocabulary: {n} {terms}…"), MenuAction::OpenConfig)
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

/// Radio items for `choices`, plus a checked, disabled "Custom (x)" row when the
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
        entries.push(MenuEntry::info(format!("Custom ({current})")).checked(true));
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
            MenuEntry::action("Open at Login", MenuAction::SetLaunchAtLogin(false)).checked(true)
        }
        LoginItem::Disabled => {
            MenuEntry::action("Open at Login", MenuAction::SetLaunchAtLogin(true))
        }
        LoginItem::RequiresApproval => MenuEntry::action(
            "Open at Login: Approve in System Settings…",
            MenuAction::OpenLoginItemsSettings,
        ),
    }
}
