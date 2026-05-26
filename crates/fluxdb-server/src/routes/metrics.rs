//! GET /metrics — Prometheus exposition format.

use axum::{extract::State, response::IntoResponse};

use crate::state::AppState;

pub async fn prometheus_metrics(State(state): State<AppState>) -> impl IntoResponse {
    let p = &state.config.metrics_prefix;
    let m = &state.metrics;

    let body = format!(
        "# HELP {p}_writes_total Total number of write operations\n\
         # TYPE {p}_writes_total counter\n\
         {p}_writes_total {writes}\n\
         \n\
         # HELP {p}_write_errors_total Total number of failed write operations\n\
         # TYPE {p}_write_errors_total counter\n\
         {p}_write_errors_total {write_errors}\n\
         \n\
         # HELP {p}_queries_total Total number of query operations\n\
         # TYPE {p}_queries_total counter\n\
         {p}_queries_total {queries}\n\
         \n\
         # HELP {p}_query_errors_total Total number of failed query operations\n\
         # TYPE {p}_query_errors_total counter\n\
         {p}_query_errors_total {query_errors}\n\
         \n\
         # HELP {p}_bytes_written_total Total bytes written\n\
         # TYPE {p}_bytes_written_total counter\n\
         {p}_bytes_written_total {bytes}\n\
         \n\
         # HELP {p}_series_count Number of distinct series\n\
         # TYPE {p}_series_count gauge\n\
         {p}_series_count {series}\n\
         \n\
         # HELP {p}_point_count_total Total data points stored\n\
         # TYPE {p}_point_count_total gauge\n\
         {p}_point_count_total {points}\n",
        p = p,
        writes       = m.writes_total(),
        write_errors = m.write_errors(),
        queries      = m.queries_total(),
        query_errors = m.query_errors(),
        bytes        = m.bytes_written(),
        series       = state.db.series().len(),
        points       = state.db.point_count(),
    );

    ([("content-type", "text/plain; version=0.0.4; charset=utf-8")], body)
}
