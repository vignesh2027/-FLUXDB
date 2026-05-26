//! `fluxdb query` command.

use anyhow::Result;
use serde_json::Value;

pub struct QueryOpts {
    pub host: String,
    pub sql: String,
    pub format: OutputFormat,
}

#[derive(Debug, Clone, clap::ValueEnum, Default)]
pub enum OutputFormat {
    #[default]
    Table,
    Json,
    Csv,
}

pub async fn run(opts: QueryOpts) -> Result<()> {
    let client = reqwest::Client::new();
    let url = format!("{}/query", opts.host.trim_end_matches('/'));

    let resp = client.post(&url)
        .json(&serde_json::json!({ "q": opts.sql }))
        .send()
        .await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("query failed ({status}): {text}");
    }

    let body: Value = resp.json().await?;

    match opts.format {
        OutputFormat::Json => crate::output::print_json(&body),
        OutputFormat::Table => print_as_table(&body),
        OutputFormat::Csv   => print_as_csv(&body),
    }

    Ok(())
}

fn print_as_table(body: &Value) {
    let results = body["results"].as_array().cloned().unwrap_or_default();
    for sr in &results {
        let series  = sr["series"].as_str().unwrap_or("?");
        let columns = sr["columns"].as_array().cloned().unwrap_or_default();
        let values  = sr["values"].as_array().cloned().unwrap_or_default();

        println!("\nSeries: {series}");
        let cols: Vec<String> = columns.iter()
            .map(|c| c.as_str().unwrap_or("").to_string())
            .collect();

        let mut rows: Vec<Vec<Value>> = Vec::new();
        for v in &values {
            let mut row = vec![Value::Number(
                serde_json::Number::from(v["timestamp"].as_i64().unwrap_or(0))
            )];
            if let Value::Object(fields) = &v["fields"] {
                for c in cols.iter().skip(1) {
                    row.push(fields.get(c).cloned().unwrap_or(Value::Null));
                }
            }
            rows.push(row);
        }
        crate::output::print_table(&cols, &rows);
    }

    if let Some(n) = body["rows_returned"].as_u64() {
        println!("\n{n} row(s) returned");
    }
}

fn print_as_csv(body: &Value) {
    let results = body["results"].as_array().cloned().unwrap_or_default();
    for sr in &results {
        let series  = sr["series"].as_str().unwrap_or("?");
        let columns = sr["columns"].as_array().cloned().unwrap_or_default();
        let values  = sr["values"].as_array().cloned().unwrap_or_default();

        println!("# series: {series}");
        let cols: Vec<String> = columns.iter()
            .map(|c| c.as_str().unwrap_or("").to_string())
            .collect();

        let rows: Vec<Vec<Value>> = values.iter().map(|v| {
            let mut row = vec![Value::Number(
                serde_json::Number::from(v["timestamp"].as_i64().unwrap_or(0))
            )];
            if let Value::Object(fields) = &v["fields"] {
                for c in cols.iter().skip(1) {
                    row.push(fields.get(c).cloned().unwrap_or(Value::Null));
                }
            }
            row
        }).collect();
        crate::output::print_csv(&cols, &rows);
    }
}
