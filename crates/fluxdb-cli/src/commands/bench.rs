//! `fluxdb bench` — built-in write throughput benchmark.

use anyhow::Result;
use std::time::Instant;

pub struct BenchOpts {
    pub host: String,
    pub count: u64,
    pub batch_size: usize,
    pub measurement: String,
}

pub async fn run(opts: BenchOpts) -> Result<()> {
    let client = reqwest::Client::new();
    let url = format!("{}/write", opts.host.trim_end_matches('/'));
    let total = opts.count;
    let batch = opts.batch_size;

    println!("Benchmarking {total} writes to {url} in batches of {batch}...");
    let start = Instant::now();
    let mut written = 0u64;

    let base_ts = fluxdb_core::types::ts::now();

    // Write in batches via line protocol endpoint.
    let lp_url = format!("{}/write/line", opts.host.trim_end_matches('/'));
    while written < total {
        let take = (total - written).min(batch as u64) as usize;
        let body: String = (0..take).map(|i| {
            let ts = base_ts + (written + i as u64) as i64;
            format!("{},host=bench value={:.4} {ts}\n", opts.measurement, (written as f64 + i as f64) * 0.001)
        }).collect();

        let resp = client.post(&lp_url)
            .header("content-type", "text/plain")
            .body(body)
            .send()
            .await?;

        if !resp.status().is_success() {
            let status = resp.status();
            anyhow::bail!("server returned {status}");
        }
        written += take as u64;
    }

    let elapsed = start.elapsed();
    let throughput = written as f64 / elapsed.as_secs_f64();
    println!("Written: {written}");
    println!("Elapsed: {:.3}s", elapsed.as_secs_f64());
    println!("Throughput: {throughput:.0} writes/sec");
    Ok(())
}
