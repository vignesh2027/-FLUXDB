//! POST /query — FluxQL query endpoint.

use axum::{
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use fluxdb_core::query::executor::Executor;
use fluxdb_core::types::{QueryResult, Row};

use crate::state::AppState;

#[derive(Debug, Deserialize)]
pub struct QueryRequest {
    pub q: String,
    #[serde(default = "default_format")]
    pub format: QueryFormat,
}

fn default_format() -> QueryFormat { QueryFormat::Json }

#[derive(Debug, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum QueryFormat {
    #[default]
    Json,
    Csv,
}

#[derive(Debug, Serialize)]
pub struct QueryResponse {
    pub results: Vec<SeriesResponse>,
    pub rows_returned: usize,
}

#[derive(Debug, Serialize)]
pub struct SeriesResponse {
    pub series: String,
    pub tags: BTreeMap<String, String>,
    pub columns: Vec<String>,
    pub values: Vec<RowResponse>,
}

#[derive(Debug, Serialize)]
pub struct RowResponse {
    pub timestamp: i64,
    pub fields: BTreeMap<String, f64>,
}

pub async fn query_handler(
    State(state): State<AppState>,
    Json(req): Json<QueryRequest>,
) -> impl IntoResponse {
    state.metrics.inc_queries();

    let executor = Executor::new(&state.db);
    match executor.execute(&req.q) {
        Ok(result) => {
            let (response, total) = convert_result(result);
            tracing::debug!(sql = %req.q, rows = total, "query executed");
            (StatusCode::OK, Json(response)).into_response()
        }
        Err(e) => {
            state.metrics.inc_query_errors();
            tracing::warn!(sql = %req.q, error = %e, "query failed");
            (StatusCode::BAD_REQUEST, e.to_string()).into_response()
        }
    }
}

fn convert_result(qr: QueryResult) -> (QueryResponse, usize) {
    let mut total = 0usize;
    let results = qr.results.into_iter().map(|sr| {
        let tags: BTreeMap<String, String> = sr.series.tags.clone();
        let values: Vec<RowResponse> = sr.rows.iter().map(|r: &Row| {
            total += 1;
            RowResponse {
                timestamp: r.timestamp,
                fields: r.fields.iter()
                    .filter_map(|(k, v)| {
                        if let fluxdb_core::types::Value::Float(f) = v {
                            Some((k.clone(), *f))
                        } else { None }
                    })
                    .collect::<BTreeMap<_, _>>(),
            }
        }).collect();
        SeriesResponse {
            series: sr.series.measurement.clone(),
            tags,
            columns: sr.columns.clone(),
            values,
        }
    }).collect();
    (QueryResponse { results, rows_returned: total }, total)
}
