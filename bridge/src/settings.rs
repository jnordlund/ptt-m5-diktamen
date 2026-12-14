//! Live, persisted Bridge settings.
//!
//! `config.toml` stays the single source of truth (`spec.md` §9). The
//! [`SettingsStore`] owns the parsed file, writes single-key changes back with
//! `toml_edit` (comments and order survive), hot-reloads external edits, and
//! hands out a cheap [`LiveConfig`] handle that the WebSocket and worker read
//! per connection / per Dictation Session.

use crate::config::{Config, ConfigError, InputGain};
use notify::{RecursiveMode, Watcher};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use thiserror::Error;
use tokio::sync::watch;
use tracing::{info, warn};

/// How long the watcher waits for a burst of file events to settle.
const RELOAD_DEBOUNCE: Duration = Duration::from_millis(150);

#[derive(Debug, Error)]
pub enum SettingsError {
    #[error(transparent)]
    Config(#[from] ConfigError),
    #[error("config.toml is not valid TOML: {0}")]
    Toml(#[from] toml_edit::TomlError),
    #[error("failed to access config file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("failed to watch config file: {0}")]
    Watch(#[from] notify::Error),
}

/// A shared handle to the currently effective [`Config`].
#[derive(Debug, Clone)]
pub struct LiveConfig {
    inner: Arc<watch::Sender<Arc<Config>>>,
}

impl LiveConfig {
    pub fn new(config: Config) -> Self {
        Self {
            inner: Arc::new(watch::Sender::new(Arc::new(config))),
        }
    }

    /// Snapshot of the current settings. Cheap; take one per Dictation Session.
    pub fn get(&self) -> Arc<Config> {
        Arc::clone(&self.inner.borrow())
    }

    /// Notified whenever the effective settings are replaced.
    pub fn subscribe(&self) -> watch::Receiver<Arc<Config>> {
        self.inner.subscribe()
    }

    fn set(&self, config: Config) {
        self.inner.send_replace(Arc::new(config));
    }
}

impl From<Config> for LiveConfig {
    fn from(config: Config) -> Self {
        Self::new(config)
    }
}

/// What the Status Menu needs to know about the settings file itself.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SettingsStatus {
    /// Set while `config.toml` on disk is invalid; the last valid config keeps running.
    pub error: Option<String>,
    /// `bind_addr`, `port` or `auth_token` on disk differ from the running listener.
    pub restart_required: bool,
}

/// A single user-facing setting that can be changed at runtime.
#[derive(Debug, Clone, PartialEq)]
pub enum Setting {
    InputGain(InputGain),
    MinRms(f32),
    ModelPath(PathBuf),
    Language(String),
    TrailingSpace(bool),
    Vocabulary(Vec<String>),
}

impl Setting {
    fn key(&self) -> &'static str {
        match self {
            Setting::InputGain(_) => "input_gain",
            Setting::MinRms(_) => "min_rms",
            Setting::ModelPath(_) => "model_path",
            Setting::Language(_) => "language",
            Setting::TrailingSpace(_) => "trailing_space",
            Setting::Vocabulary(_) => "vocabulary",
        }
    }

    fn toml_value(&self) -> toml_edit::Value {
        match self {
            Setting::InputGain(gain) => gain.as_str().into(),
            // Go through f32's shortest Display so 0.035 is written as 0.035,
            // not as the widened 0.03500000014901161.
            Setting::MinRms(rms) => rms
                .to_string()
                .parse::<f64>()
                .unwrap_or(f64::from(*rms))
                .into(),
            Setting::ModelPath(path) => path.to_string_lossy().as_ref().into(),
            Setting::Language(lang) => lang.as_str().into(),
            Setting::TrailingSpace(on) => (*on).into(),
            Setting::Vocabulary(terms) => {
                toml_edit::Value::Array(terms.iter().map(String::as_str).collect())
            }
        }
    }
}

/// Rewrite one key of a `config.toml` document, keeping every comment, the
/// key order and the value's trailing comment. Missing keys are appended.
pub fn write_setting(raw: &str, setting: &Setting) -> Result<String, SettingsError> {
    let mut doc: toml_edit::DocumentMut = raw.parse()?;
    let mut value = setting.toml_value();
    match doc
        .get_mut(setting.key())
        .and_then(|item| item.as_value_mut())
    {
        Some(existing) => {
            *value.decor_mut() = existing.decor().clone();
            *existing = value;
        }
        None => {
            doc.insert(setting.key(), toml_edit::Item::Value(value));
        }
    }
    Ok(doc.to_string())
}

/// A random 32-character hex token (128 bits) for the Handset handshake.
pub fn generate_auth_token() -> String {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).expect("OS random number generator unavailable");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The `config.toml` written on first start.
fn default_config_toml(auth_token: &str) -> String {
    let defaults = Config::default();
    let mut doc = toml_edit::DocumentMut::new();
    doc.insert("bind_addr", toml_edit::value(defaults.bind_addr.as_str()));
    doc.insert("port", toml_edit::value(i64::from(defaults.port)));
    doc.insert("auth_token", toml_edit::value(auth_token));
    let mut raw = String::from(
        "# ptt-bridge configuration, created automatically on first start.\n\
         # Copy auth_token into the Handset's secrets.h.\n\
         # bind_addr, port and auth_token take effect after restarting the Bridge.\n",
    );
    raw.push_str(&doc.to_string());
    for setting in [
        Setting::ModelPath(defaults.model_path.clone()),
        Setting::Language(defaults.language.clone()),
        Setting::InputGain(defaults.input_gain),
        Setting::MinRms(defaults.min_rms),
        Setting::TrailingSpace(defaults.trailing_space),
        Setting::Vocabulary(defaults.vocabulary.clone()),
    ] {
        raw = write_setting(&raw, &setting).expect("defaults are valid TOML");
    }
    raw
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct NetworkSettings {
    bind_addr: String,
    port: u16,
    auth_token: String,
}

impl NetworkSettings {
    fn of(cfg: &Config) -> Self {
        Self {
            bind_addr: cfg.bind_addr.clone(),
            port: cfg.port,
            auth_token: cfg.auth_token.clone(),
        }
    }

    fn pin(&self, cfg: &mut Config) {
        cfg.bind_addr = self.bind_addr.clone();
        cfg.port = self.port;
        cfg.auth_token = self.auth_token.clone();
    }
}

/// Owns `config.toml`: loading, write-back, hot reload and status.
pub struct SettingsStore {
    path: PathBuf,
    live: LiveConfig,
    /// The network settings the listener was started with; never applied live.
    running: NetworkSettings,
    status_tx: watch::Sender<SettingsStatus>,
    /// Serializes read-modify-write cycles on the file.
    file_lock: Mutex<()>,
}

impl SettingsStore {
    /// Load `path`, or create it from defaults with a random `auth_token`.
    /// Returns the store and whether the file was created.
    pub fn load_or_create(path: &Path) -> Result<(Self, bool), SettingsError> {
        let created = !path.exists();
        if created {
            if let Some(parent) = path.parent() {
                std::fs::create_dir_all(parent).map_err(|source| SettingsError::Io {
                    path: parent.to_path_buf(),
                    source,
                })?;
            }
            write_file(path, &default_config_toml(&generate_auth_token()))?;
            info!("Created {} with a new auth_token", path.display());
        }
        let config = Config::from_file(path)?;
        let store = Self {
            path: path.to_path_buf(),
            running: NetworkSettings::of(&config),
            live: LiveConfig::new(config),
            status_tx: watch::Sender::new(SettingsStatus::default()),
            file_lock: Mutex::new(()),
        };
        Ok((store, created))
    }

    /// The `config.toml` this store owns.
    pub fn path(&self) -> &Path {
        &self.path
    }

    pub fn live(&self) -> LiveConfig {
        self.live.clone()
    }

    pub fn current(&self) -> Arc<Config> {
        self.live.get()
    }

    pub fn status(&self) -> watch::Receiver<SettingsStatus> {
        self.status_tx.subscribe()
    }

    /// Persist one setting to `config.toml` and apply it. Refuses (without
    /// touching the file) if the file is currently invalid.
    pub fn update(&self, setting: Setting) -> Result<(), SettingsError> {
        let _guard = self.file_lock.lock().expect("settings file lock poisoned");
        let raw = read_file(&self.path)?;
        let edited = write_setting(&raw, &setting)?;
        Config::from_toml_str(&edited)?;
        write_file(&self.path, &edited)?;
        self.apply_file_locked();
        Ok(())
    }

    /// Re-read `config.toml`. On error the last valid config keeps running and
    /// the error is published through [`SettingsStore::status`].
    pub fn reload(&self) {
        let _guard = self.file_lock.lock().expect("settings file lock poisoned");
        self.apply_file_locked();
    }

    fn apply_file_locked(&self) {
        match Config::from_file(&self.path) {
            Ok(mut cfg) => {
                let restart_required = NetworkSettings::of(&cfg) != self.running;
                self.running.pin(&mut cfg);
                self.live.set(cfg);
                self.publish(SettingsStatus {
                    error: None,
                    restart_required,
                });
            }
            Err(err) => {
                warn!("Ignoring invalid {}: {err}", self.path.display());
                let restart_required = self.status_tx.borrow().restart_required;
                self.publish(SettingsStatus {
                    error: Some(err.to_string()),
                    restart_required,
                });
            }
        }
    }

    fn publish(&self, status: SettingsStatus) {
        self.status_tx.send_if_modified(|current| {
            if *current == status {
                false
            } else {
                *current = status;
                true
            }
        });
    }

    /// Hot-reload `config.toml` whenever it changes on disk. Watching stops
    /// when the returned [`SettingsWatcher`] is dropped.
    pub fn watch(store: &Arc<Self>) -> Result<SettingsWatcher, SettingsError> {
        let file_name = store.path.file_name().map(|n| n.to_os_string());
        let dir = match store.path.parent() {
            Some(p) if !p.as_os_str().is_empty() => p.to_path_buf(),
            _ => PathBuf::from("."),
        };
        let (tx, rx) = std::sync::mpsc::channel::<()>();

        // Watch the directory, not the file: editors often save by renaming
        // a temp file over the original, which would orphan a file watch.
        let mut watcher =
            notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(event) = res {
                    if event
                        .paths
                        .iter()
                        .any(|p| p.file_name().map(|n| n.to_os_string()) == file_name)
                    {
                        let _ = tx.send(());
                    }
                }
            })?;
        watcher.watch(&dir, RecursiveMode::NonRecursive)?;

        let weak = Arc::downgrade(store);
        std::thread::Builder::new()
            .name("config-watch".into())
            .spawn(move || {
                while rx.recv().is_ok() {
                    while rx.recv_timeout(RELOAD_DEBOUNCE).is_ok() {}
                    match weak.upgrade() {
                        Some(store) => store.reload(),
                        None => break,
                    }
                }
            })
            .map_err(|source| SettingsError::Io {
                path: store.path.clone(),
                source,
            })?;

        Ok(SettingsWatcher { _watcher: watcher })
    }
}

/// Keeps the `config.toml` watch alive.
pub struct SettingsWatcher {
    _watcher: notify::RecommendedWatcher,
}

fn read_file(path: &Path) -> Result<String, SettingsError> {
    std::fs::read_to_string(path).map_err(|source| SettingsError::Io {
        path: path.to_path_buf(),
        source,
    })
}

fn write_file(path: &Path, raw: &str) -> Result<(), SettingsError> {
    std::fs::write(path, raw).map_err(|source| SettingsError::Io {
        path: path.to_path_buf(),
        source,
    })
}
