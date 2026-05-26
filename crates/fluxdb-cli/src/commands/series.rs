//! `fluxdb series` command — list all series.

use anyhow::Result;

pub struct SeriesOpts {
    pub host: String,
    pub format: crate::commands::query::OutputFormat,
}

pub async fn run(opts: SeriesOpts) -> Result<()> {
    let client = reqwest::Client::new();
    let url = format!("{}/series", opts.host.trim_end_matches('/'));
    let resp = client.get(&url).send().await?;

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        anyhow::bail!("server returned {status}: {text}");
    }

    let body: serde_json::Value = resp.json().await?;

    match opts.format {
        crate::commands::query::OutputFormat::Json => crate::output::print_json(&body),
        _ => {
            let series = body["series"].as_array().cloned().unwrap_or_default();
            let count = body["count"].as_u64().unwrap_or(0);
            println!("{count} series:");
            for s in &series {
                let key = s["key"].as_str().unwrap_or("?");
                println!("  {key}");
            }
        }
    }
    Ok(())
}
