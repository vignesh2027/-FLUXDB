//! POST /write  — line-protocol and JSON write endpoint.

use axum::{
    extract::State,
    http::StatusCode,
    response::IntoResponse,
    Json,
};
use serde::Deserialize;

use fluxdb_core::types::{SeriesKey, WriteEntry};

use crate::state::AppState;

/// Line-protocol format: `measurement,tag=val field=value timestamp`
#[derive(Debug, Deserialize)]
pub struct JsonWriteRequest {
    pub measurement: String,
    #[serde(default)]
    pub tags: std::collections::HashMap<String, String>,
    pub fields: std::collections::HashMap<String, f64>,
    /// Unix nanoseconds. If omitted, server uses current time.
    pub timestamp: Option<i64>,
}

pub async fn write_json(
    State(state): State<AppState>,
    Json(req): Json<JsonWriteRequest>,
) -> impl IntoResponse {
    let ts = req.timestamp.unwrap_or_else(fluxdb_core::types::ts::now);

    let mut key = SeriesKey::new(&req.measurement);
    for (k, v) in &req.tags {
        key = key.with_tag(k, v);
    }

    let mut entry = WriteEntry::new(key, ts);
    for (field, val) in &req.fields {
        entry = entry.with_field(field, *val);
    }

    let payload_size = std::mem::size_of_val(&req.fields) as u64;

    match state.db.write(entry) {
        Ok(_) => {
            state.metrics.inc_writes();
            state.metrics.add_bytes_written(payload_size);
            StatusCode::NO_CONTENT.into_response()
        }
        Err(e) => {
            state.metrics.inc_write_errors();
            tracing::error!("write error: {e}");
            (StatusCode::INTERNAL_SERVER_ERROR, e.to_string()).into_response()
        }
    }
}

/// Line-protocol text write: `measurement,tag=val field=value [timestamp]`
pub async fn write_line_protocol(
    State(state): State<AppState>,
    body: String,
) -> impl IntoResponse {
    let mut errors = Vec::new();
    let mut count = 0usize;

    for line in body.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') { continue; }
        match parse_line_protocol(line) {
            Ok(entry) => {
                if let Err(e) = state.db.write(entry) {
                    errors.push(e.to_string());
                    state.metrics.inc_write_errors();
                } else {
                    state.metrics.inc_writes();
                    state.metrics.add_bytes_written(line.len() as u64);
                    count += 1;
                }
            }
            Err(e) => { errors.push(e); }
        }
    }

    if errors.is_empty() {
        (StatusCode::NO_CONTENT, String::new()).into_response()
    } else {
        (StatusCode::BAD_REQUEST, errors.join("\n")).into_response()
    }
}

fn parse_line_protocol(line: &str) -> Result<WriteEntry, String> {
    // Format: measurement[,tag=val...] field=val[,field=val...] [timestamp]
    let mut parts = line.splitn(3, ' ');
    let meas_tags = parts.next().ok_or("empty line")?;
    let fields_str = parts.next().ok_or("missing fields")?;
    let ts_str = parts.next();

    // Parse measurement + tags.
    let mut mt = meas_tags.splitn(2, ',');
    let measurement = mt.next().unwrap_or("").to_string();
    let tag_str = mt.next().unwrap_or("");

    let mut key = SeriesKey::new(&measurement);
    for pair in tag_str.split(',').filter(|s| !s.is_empty()) {
        let mut kv = pair.splitn(2, '=');
        let k = kv.next().unwrap_or("").to_string();
        let v = kv.next().unwrap_or("").to_string();
        if !k.is_empty() { key = key.with_tag(&k, &v); }
    }

    let ts = ts_str
        .and_then(|s| s.trim().parse::<i64>().ok())
        .unwrap_or_else(fluxdb_core::types::ts::now);

    let mut entry = WriteEntry::new(key, ts);
    for pair in fields_str.split(',').filter(|s| !s.is_empty()) {
        let mut kv = pair.splitn(2, '=');
        let k = kv.next().unwrap_or("").to_string();
        let v_str = kv.next().unwrap_or("0");
        let v: f64 = v_str.trim_end_matches('i').parse().map_err(|_| format!("bad field value: {v_str}"))?;
        entry = entry.with_field(&k, v);
    }

    Ok(entry)
}
