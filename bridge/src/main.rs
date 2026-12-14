use clap::Parser;
use ptt_bridge::config::Config;
use ptt_bridge::logging::{default_log_path, RotatingFile, MAX_LOG_BYTES};
use ptt_bridge::service::{shutdown_signal, warn_if_accessibility_missing, RunningBridge};
use ptt_bridge::settings::SettingsStore;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use tracing::{error, info, warn};
use tracing_subscriber::layer::SubscriberExt;
use tracing_subscriber::util::SubscriberInitExt;
use tracing_subscriber::{fmt, EnvFilter};

#[derive(Debug, Parser)]
#[command(
    name = "ptt-bridge",
    about = "Local macOS transcription Bridge for M5Stack StickS3"
)]
struct Cli {
    /// Path to config.toml (default: ~/.config/ptt-m5-diktamen/config.toml)
    #[arg(long)]
    config: Option<PathBuf>,

    /// Run without the menu bar (logs to stderr only), e.g. for development.
    #[arg(long)]
    headless: bool,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let headless = cli.headless || !cfg!(target_os = "macos");
    let log_path = default_log_path();
    init_tracing(headless, &log_path);

    let cfg_path = cli.config.unwrap_or_else(Config::default_config_path);
    info!("Loading configuration from {}", cfg_path.display());
    let store = SettingsStore::load_or_create(&cfg_path)
        .map(|(store, _created)| Arc::new(store))
        .map_err(|err| {
            error!("{err}");
            err.to_string()
        });

    if headless {
        return match store {
            Ok(store) => run_headless(store),
            Err(_) => ExitCode::FAILURE,
        };
    }

    #[cfg(target_os = "macos")]
    ptt_bridge::app::run(store, log_path);
    ExitCode::SUCCESS
}

fn init_tracing(headless: bool, log_path: &Path) {
    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    let registry = tracing_subscriber::registry()
        .with(filter)
        .with(fmt::layer().with_writer(std::io::stderr));
    if headless {
        registry.init();
        return;
    }
    match RotatingFile::open(log_path, MAX_LOG_BYTES) {
        Ok(file) => {
            let file_layer = fmt::layer()
                .with_ansi(false)
                .with_writer(move || file.clone());
            registry.with(file_layer).init();
        }
        Err(err) => {
            registry.init();
            warn!("cannot write log file {}: {err}", log_path.display());
        }
    }
}

fn run_headless(store: Arc<SettingsStore>) -> ExitCode {
    let runtime = match tokio::runtime::Runtime::new() {
        Ok(rt) => rt,
        Err(err) => {
            error!("failed to start tokio runtime: {err}");
            return ExitCode::FAILURE;
        }
    };
    runtime.block_on(async move {
        let _watcher = SettingsStore::watch(&store)
            .map_err(|err| warn!("config.toml hot reload disabled: {err}"))
            .ok();
        warn_if_accessibility_missing();

        let bridge = match RunningBridge::start(&store, None).await {
            Ok(bridge) => bridge,
            Err(err) => {
                error!("{err}");
                return ExitCode::FAILURE;
            }
        };
        shutdown_signal().await;
        info!("Shutting down Bridge...");
        bridge.shutdown().await;
        ExitCode::SUCCESS
    })
}
