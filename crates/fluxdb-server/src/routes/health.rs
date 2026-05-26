//! GET /health — liveness and readiness probes.

use axum::{extract::State, Json, response::IntoResponse};
use serde::Serialize;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct HealthResponse {
    pub status: &'static str,
    pub series_count: usize,
    pub point_count: u64,
    pub version: &'static str,
}

pub async fn health(State(state): State<AppState>) -> impl IntoResponse {
    Json(HealthResponse {
        status: "ok",
        series_count: state.db.series().len(),
        point_count:  state.db.point_count(),
        version: env!("CARGO_PKG_VERSION"),
    })
}
