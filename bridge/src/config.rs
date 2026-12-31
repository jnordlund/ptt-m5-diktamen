use serde::Deserialize;
use std::path::{Path, PathBuf};
use thiserror::Error;

pub const DEFAULT_BIND_ADDR: &str = "0.0.0.0";
pub const DEFAULT_PORT: u16 = 8765;
pub const DEFAULT_LANGUAGE: &str = "sv";
pub const DEFAULT_MIN_DURATION_MS: u64 = 250;
pub const DEFAULT_MIN_RMS: f32 = 0.04;
pub const DEFAULT_MAX_DURATION_S: u64 = 120;
pub const DEFAULT_RESTORE_DELAY_MS: u64 = 150;
pub const DEFAULT_TRAILING_SPACE: bool = false;
/// `language` value that lets the model autodetect the spoken language.
pub const AUTO_LANGUAGE: &str = "auto";

/// Software amplification applied after the Silence Gate (see `spec.md` §9).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
pub enum InputGain {
    #[default]
    #[serde(rename = "off")]
    Off,
    #[serde(rename = "+6db")]
    Plus6Db,
    #[serde(rename = "+12db")]
    Plus12Db,
    #[serde(rename = "+18db")]
    Plus18Db,
    #[serde(rename = "auto")]
    Auto,
}

impl InputGain {
    /// The `config.toml` spelling of this value.
    pub fn as_str(self) -> &'static str {
        match self {
            InputGain::Off => "off",
            InputGain::Plus6Db => "+6db",
            InputGain::Plus12Db => "+12db",
            InputGain::Plus18Db => "+18db",
            InputGain::Auto => "auto",
        }
    }
}

#[derive(Debug, Error)]
pub enum ConfigError {
    #[error("failed to read config file {path}: {source}")]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },
    #[error("invalid TOML configuration: {0}")]
    Parse(#[from] toml::de::Error),
    #[error("auth_token must not be empty")]
    EmptyAuthToken,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(default)]
pub struct Config {
    pub bind_addr: String,
    pub port: u16,
    pub auth_token: String,
    pub model_path: PathBuf,
    pub language: String,
    pub min_duration_ms: u64,
    pub min_rms: f32,
    pub max_duration_s: u64,
    pub restore_delay_ms: u64,
    pub trailing_space: bool,
    pub input_gain: InputGain,
    pub vocabulary: Vec<String>,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            bind_addr: DEFAULT_BIND_ADDR.to_string(),
            port: DEFAULT_PORT,
            auth_token: String::new(),
            model_path: default_model_path(),
            language: DEFAULT_LANGUAGE.to_string(),
            min_duration_ms: DEFAULT_MIN_DURATION_MS,
            min_rms: DEFAULT_MIN_RMS,
            max_duration_s: DEFAULT_MAX_DURATION_S,
            restore_delay_ms: DEFAULT_RESTORE_DELAY_MS,
            trailing_space: DEFAULT_TRAILING_SPACE,
            input_gain: InputGain::default(),
            vocabulary: Vec::new(),
        }
    }
}

impl Config {
    pub fn default_config_path() -> PathBuf {
        dirs::home_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join(".config")
            .join("ptt-m5-diktamen")
            .join("config.toml")
    }

    pub fn from_file(path: &Path) -> Result<Self, ConfigError> {
        let raw = std::fs::read_to_string(path).map_err(|source| ConfigError::Io {
            path: path.to_path_buf(),
            source,
        })?;
        Self::from_toml_str(&raw)
    }

    pub fn from_toml_str(raw: &str) -> Result<Self, ConfigError> {
        let mut cfg: Config = toml::from_str(raw)?;
        if cfg.auth_token.trim().is_empty() {
            return Err(ConfigError::EmptyAuthToken);
        }
        cfg.model_path = expand_tilde(&cfg.model_path);
        Ok(cfg)
    }

    /// Language hint for the transcriber: `None` when `language = "auto"`.
    pub fn language_hint(&self) -> Option<&str> {
        if self.language.eq_ignore_ascii_case(AUTO_LANGUAGE) {
            None
        } else {
            Some(&self.language)
        }
    }
}

fn default_model_path() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("Library")
        .join("Application Support")
        .join("com.pais.handy")
        .join("models")
        .join("pianissimo-sv-Q8_0.gguf")
}

fn expand_tilde(path: &Path) -> PathBuf {
    let s = path.to_string_lossy();
    if let Some(rest) = s.strip_prefix("~/") {
        if let Some(home) = dirs::home_dir() {
            return home.join(rest);
        }
    }
    path.to_path_buf()
}
