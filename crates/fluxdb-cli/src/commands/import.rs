//! `fluxdb import` — bulk import from CSV or line-protocol file.

use anyhow::Result;
use std::path::PathBuf;

pub struct ImportOpts {
    pub host: String,
    pub file: PathBuf,
    pub batch_size: usize,
}

pub async fn run(opts: ImportOpts) -> Result<()> {
    let content = tokio::fs::read_to_string(&opts.file).await?;
    let lines: Vec<&str> = content.lines().filter(|l| {
        !l.trim().is_empty() && !l.starts_with('#')
    }).collect();

    let total = lines.len();
    let batch = opts.batch_size;
    let client = reqwest::Client::new();
    let url = format!("{}/write/line", opts.host.trim_end_matches('/'));

    let mut imported = 0usize;
    let mut chunk_start = 0;

    while chunk_start < total {
        let end = (chunk_start + batch).min(total);
        let body = lines[chunk_start..end].join("\n");
        let resp = client.post(&url)
            .header("content-type", "text/plain")
            .body(body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            let text = resp.text().await.unwrap_or_default();
            eprintln!("Batch {chunk_start}..{end} failed ({status}): {text}");
        } else {
            imported += end - chunk_start;
        }
        chunk_start = end;
    }

    crate::output::print_success(&format!("Imported {imported}/{total} lines from {:?}", opts.file));
    Ok(())
}
