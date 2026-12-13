use clap::Parser;
use ptt_bridge::config::Config;
use ptt_bridge::mdns::MdnsAdvertiser;
use ptt_bridge::paster::{default_paster, is_accessibility_trusted};
use ptt_bridge::transcriber::PianissimoTranscriber;
use ptt_bridge::ws::Bridge;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tracing::{error, info, warn};

#[derive(Debug, Parser)]
#[command(name = "ptt-bridge", about = "Local macOS transcription Bridge for M5Stack StickS3")]
struct Cli {
    /// Path to config.toml (default: ~/.config/ptt-m5-diktamen/config.toml)
    #[arg(long)]
    config: Option<PathBuf>,
}

#[tokio::main]
async fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if let Err(err) = run().await {
        error!("{err}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let cli = Cli::parse();
    let cfg_path = cli.config.unwrap_or_else(Config::default_config_path);
    info!("Loading configuration from {}", cfg_path.display());
    let config = Config::from_file(&cfg_path)?;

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

    let transcriber = Arc::new(PianissimoTranscriber::load_and_warmup(&config)?);
    let paster = default_paster(Duration::from_millis(config.restore_delay_ms));
    let bridge = Bridge::bind(config.clone(), transcriber, paster).await?;
    let local_addr = bridge.local_addr();
    info!("Bridge WebSocket listening on ws://{local_addr}/ws");

    let mdns = MdnsAdvertiser::start(local_addr.port())?;
    let handle = bridge.spawn();

    wait_for_shutdown().await;
    info!("Shutting down Bridge...");
    mdns.shutdown();
    handle.shutdown().await;
    Ok(())
}

async fn wait_for_shutdown() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };

    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut sig) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            sig.recv().await;
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        _ = ctrl_c => {},
        _ = terminate => {},
    }
}
