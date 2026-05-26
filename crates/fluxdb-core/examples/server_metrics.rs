//! Example: collecting server metrics into FluxDB.
//!
//! Run with: cargo run --example server_metrics

use fluxdb_core::db::DB;
use fluxdb_core::query::executor::Executor;
use fluxdb_core::types::{SeriesKey, WriteEntry, ts};
use tempfile::TempDir;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new()?;
    let db = DB::open(dir.path())?;

    println!("FluxDB Server Metrics Example");
    println!("================================");

    let now = ts::now();
    let hosts = ["web01", "web02", "db01"];

    // Simulate 60 seconds of server metrics.
    for sec in 0..60i64 {
        let ts = now + sec * 1_000_000_000; // 1s intervals
        for host in hosts {
            let cpu = SeriesKey::new("cpu_usage").with_tag("host", host);
            let mem = SeriesKey::new("mem_usage").with_tag("host", host);

            let cpu_val = 20.0 + (sec as f64 * 0.5).sin() * 15.0;
            let mem_val = 60.0 + (sec as f64 * 0.3).cos() * 10.0;

            db.write(WriteEntry::new(cpu, ts).with_field("percent", cpu_val))?;
            db.write(WriteEntry::new(mem, ts).with_field("percent", mem_val))?;
        }
    }

    println!("Written 60s × {} hosts × 2 metrics = {} points",
        hosts.len(), 60 * hosts.len() * 2);

    let exec = Executor::new(&db);

    // Query average CPU per host.
    for host in hosts {
        let q = format!(
            "SELECT avg(percent) FROM cpu_usage WHERE host = '{host}'"
        );
        let result = exec.execute(&q)?;
        if let Some(sr) = result.results.first() {
            if let Some(row) = sr.rows.first() {
                if let Some(fluxdb_core::types::Value::Float(avg)) = row.fields.get("avg") {
                    println!("  {host} avg CPU: {avg:.2}%");
                }
            }
        }
    }

    // Overall max CPU.
    let result = exec.execute("SELECT max(percent) FROM cpu_usage")?;
    for sr in &result.results {
        let host = sr.series.tags.get("host").map(|s| s.as_str()).unwrap_or("?");
        for row in &sr.rows {
            if let Some(fluxdb_core::types::Value::Float(max)) = row.fields.get("max") {
                println!("  Max CPU spike: {max:.2}% on {host}");
            }
        }
    }

    println!("\nAll done! Series tracked: {}", db.series().len());
    Ok(())
}
