//! CLI entry point for the SDR-Recorder NVR v2 Axum server.

use std::net::SocketAddr;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;
use sdr_core::config::AppConfig;
use sdr_core::db::{
    get_active_channels, get_radio_config, get_system_settings, init_db, open_connection,
};
use sdr_server::app::build_router;
use sdr_server::auth::reset_admin_password;
use sdr_server::ingest::rtlsdr::IngestEngine;
use sdr_server::retention_worker::spawn_retention_worker;
use sdr_server::state::AppState;
use tracing_subscriber::EnvFilter;

#[derive(Debug, Parser)]
#[command(name = "sdr-recorder", about = "SDR-Recorder NVR v2 Server")]
struct Cli {
    /// Host IP address to bind (defaults to SDR_HOST env or 0.0.0.0).
    #[arg(long)]
    host: Option<String>,

    /// TCP port to bind (defaults to SDR_PORT env or 8000).
    #[arg(long)]
    port: Option<u16>,

    /// Reset the admin user's password to DEFAULT_ADMIN_PASSWORD (default 12345) and exit.
    #[arg(long)]
    reset_password: bool,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let config = AppConfig::from_env();
    init_db(&config.db_path, &config)?;

    if cli.reset_password {
        reset_admin_password(&config)?;
        println!(
            "Successfully reset password for '{}' to default.",
            config.default_admin_username
        );
        return Ok(());
    }

    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info")),
        )
        .init();

    let conn = open_connection(&config.db_path)?;
    let radio_cfg = get_radio_config(&conn)?;
    let active_channels = get_active_channels(&conn)?;
    let system_settings = get_system_settings(&conn)?;
    drop(conn);

    let host = cli
        .host
        .or_else(|| {
            std::env::var("SDR_HOST")
                .ok()
                .filter(|v| !v.trim().is_empty())
        })
        .unwrap_or_else(|| "0.0.0.0".to_string());
    let port = cli.port.unwrap_or(config.sdr_port);
    let addr: SocketAddr = format!("{host}:{port}").parse()?;
    let engine = Arc::new(IngestEngine::new(
        config.clone(),
        radio_cfg,
        active_channels,
        system_settings,
    ));
    let mut ingest_handle = engine.start();
    let retention_handle = spawn_retention_worker(config.clone());

    let state = AppState::new(config, false, Arc::clone(&engine) as _);
    let router = build_router(state);

    tracing::info!(%addr, "starting SDR-Recorder NVR v2 server");
    let listener = tokio::net::TcpListener::bind(addr).await?;
    axum::serve(listener, router)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    tracing::info!("HTTP server stopped, flushing SDR ingest engine");
    engine.request_shutdown();
    match tokio::time::timeout(Duration::from_secs(5), &mut ingest_handle).await {
        Ok(Ok(())) => {}
        Ok(Err(err)) => {
            tracing::warn!(error = %err, "ingest task failed during shutdown");
        }
        Err(_) => {
            tracing::warn!("timed out waiting for ingest task shutdown; aborting");
            ingest_handle.abort();
            let _ = ingest_handle.await;
        }
    }
    retention_handle.abort();
    let _ = retention_handle.await;
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = async {
        if let Err(err) = tokio::signal::ctrl_c().await {
            tracing::warn!(error = %err, "failed to install Ctrl+C signal handler");
            std::future::pending::<()>().await;
        }
    };

    #[cfg(unix)]
    let terminate = async {
        match tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()) {
            Ok(mut sig) => {
                sig.recv().await;
            }
            Err(err) => {
                tracing::warn!(error = %err, "failed to install SIGTERM signal handler");
                std::future::pending::<()>().await;
            }
        }
    };

    #[cfg(not(unix))]
    let terminate = std::future::pending::<()>();

    tokio::select! {
        () = ctrl_c => tracing::info!("received SIGINT/Ctrl+C, initiating graceful shutdown"),
        () = terminate => tracing::info!("received SIGTERM, initiating graceful shutdown"),
    }
}
