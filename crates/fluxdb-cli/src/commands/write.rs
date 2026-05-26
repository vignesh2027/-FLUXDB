//! `fluxdb write` command.

use anyhow::Result;
use serde_json::json;

pub struct WriteOpts {
    pub host: String,
    pub measurement: String,
    pub tags: Vec<String>,    // "key=value" pairs
    pub fields: Vec<String>,  // "key=value" pairs
    pub timestamp: Option<i64>,
}

pub async fn run(opts: WriteOpts) -> Result<()> {
    let mut tags = std::collections::HashMap::new();
    for t in &opts.tags {
        let (k, v) = t.split_once('=').ok_or_else(|| anyhow::anyhow!("invalid tag: {t}"))?;
        tags.insert(k.to_string(), v.to_string());
    }

    let mut fields = std::collections::HashMap::new();
    for f in &opts.fields {
        let (k, v) = f.split_once('=').ok_or_else(|| anyhow::anyhow!("invalid field: {f}"))?;
        let val: f64 = v.parse().map_err(|_| anyhow::anyhow!("field value must be numeric: {v}"))?;
        fields.insert(k.to_string(), val);
    }

    let body = json!({
        "measurement": opts.measurement,
        "tags": tags,
        "fields": fields,
        "timestamp": opts.timestamp,
    });

    let client = reqwest::Client::new();
    let url = format!("{}/write", opts.host.trim_end_matches('/'));
    let resp = client.post(&url).json(&body).send().await?;

    if resp.status().is_success() {
        crate::output::print_success("write accepted");
    } else {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("server returned {status}: {text}");
    }
    Ok(())
}
