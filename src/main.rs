mod config;
mod files;
mod git;
mod output;
mod params;
mod process;
mod search;
mod server;
mod telemetry;
mod work;
mod workflow;

use anyhow::Result;
use axum::{Router, routing::get};
use config::Config;
use rmcp::transport::streamable_http_server::{
    StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
};
use server::DevServer;
use std::sync::Arc;
use tracing_subscriber::EnvFilter;

#[tokio::main]
async fn main() -> Result<()> {
    tracing_subscriber::fmt()
        .with_env_filter(
            EnvFilter::try_from_default_env().unwrap_or_else(|_| "warn,chat_devkit=info".into()),
        )
        .json()
        .with_ansi(false)
        .with_writer(std::io::stderr)
        .init();
    let config = Arc::new(Config::from_env()?);
    let listener =
        tokio::net::TcpListener::bind(format!("{}:{}", config.host, config.port)).await?;
    let server = DevServer::new(config.clone());
    let service = StreamableHttpService::new(
        move || Ok(server.clone()),
        LocalSessionManager::default().into(),
        StreamableHttpServerConfig::default()
            .with_legacy_session_mode(false)
            .with_json_response(true),
    );
    let router = Router::new()
        .route("/healthz", get(|| async { "ok" }))
        .nest_service("/mcp", service);
    tracing::info!(
        "chat-devkit listening on http://{}:{}/mcp",
        config.host,
        config.port
    );
    axum::serve(listener, router)
        .with_graceful_shutdown(async {
            let _ = tokio::signal::ctrl_c().await;
        })
        .await?;
    Ok(())
}
