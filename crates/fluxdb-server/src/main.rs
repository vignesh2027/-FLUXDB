//! FluxDB HTTP Server — production-grade time-series database API.

mod config;
mod state;
mod routes;

use std::sync::Arc;
use std::time::Duration;

use axum::{
    Router,
    routing::{get, post},
};
use tower_http::{cors::CorsLayer, trace::TraceLayer};
use tracing_subscriber::EnvFilter;

use fluxdb_core::db::DB;

use config::ServerConfig;
use state::AppState;

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cfg = ServerConfig::from_env();

    match cfg.log_format {
        config::LogFormat::Json => {
            tracing_subscriber::fmt()
                .json()
                .with_env_filter(EnvFilter::from_default_env()
                    .add_directive("fluxdb=info".parse()?))
                .init();
        }
        config::LogFormat::Pretty => {
            tracing_subscriber::fmt()
                .pretty()
                .with_env_filter(EnvFilter::from_default_env()
                    .add_directive("fluxdb=info".parse()?))
                .init();
        }
    }

    let data_dir = std::path::Path::new(&cfg.data_dir);
    tracing::info!(data_dir = %data_dir.display(), "opening database");
    let db = Arc::new(DB::open(data_dir)?);

    let state = AppState::new(db.clone(), cfg.clone());
    let bind_addr = cfg.bind_addr();

    // Background flush task.
    let flush_db = db.clone();
    let flush_ms = cfg.flush_interval_ms;
    tokio::spawn(async move {
        loop {
            tokio::time::sleep(Duration::from_millis(flush_ms)).await;
            if let Err(e) = flush_db.flush() {
                tracing::warn!("background flush error: {e}");
            }
        }
    });

    let app = Router::new()
        .route("/write",      post(routes::write::write_json))
        .route("/write/line", post(routes::write::write_line_protocol))
        .route("/query",      post(routes::query::query_handler))
        .route("/series",     get(routes::series::list_series))
        .route("/health",     get(routes::health::health))
        .route("/metrics",    get(routes::metrics::prometheus_metrics))
        .layer(CorsLayer::permissive())
        .layer(TraceLayer::new_for_http())
        .with_state(state);

    tracing::info!("FluxDB server listening on http://{bind_addr}");
    let listener = tokio::net::TcpListener::bind(&bind_addr).await?;
    axum::serve(listener, app).await?;
    Ok(())
}
