use clap::Parser;
use ptt_bridge::config::Config;
use ptt_bridge::mdns::MdnsAdvertiser;
use ptt_bridge::server::BridgeServer;
use ptt_bridge::transcriber::PianissimoTranscriber;
use std::path::PathBuf;
use std::sync::Arc;
use tracing::{error, info};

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

    let transcriber = Arc::new(PianissimoTranscriber::load_and_warmup(&config)?);
    let server = BridgeServer::bind(config.clone(), transcriber).await?;
    let local_addr = server.local_addr();
    info!("Bridge WebSocket listening on ws://{local_addr}/ws");

    let mdns = MdnsAdvertiser::start(local_addr.port())?;
    let handle = server.spawn();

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
