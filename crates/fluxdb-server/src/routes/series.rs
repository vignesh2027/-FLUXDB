//! GET /series — list all known series.

use axum::{extract::State, Json, response::IntoResponse};
use serde::Serialize;

use crate::state::AppState;

#[derive(Debug, Serialize)]
pub struct SeriesListResponse {
    pub series: Vec<SeriesInfo>,
    pub count: usize,
}

#[derive(Debug, Serialize)]
pub struct SeriesInfo {
    pub measurement: String,
    pub tags: std::collections::BTreeMap<String, String>,
    pub key: String,
}

pub async fn list_series(State(state): State<AppState>) -> impl IntoResponse {
    let all = state.db.series();
    let count = all.len();
    let series = all.into_iter().map(|k| SeriesInfo {
        key: k.to_string_key(),
        measurement: k.measurement.clone(),
        tags: k.tags.clone(),
    }).collect();
    Json(SeriesListResponse { series, count })
}
