//! Example: storing and querying OHLCV stock price data.
//!
//! Run with: cargo run --example stock_prices

use fluxdb_core::db::DB;
use fluxdb_core::query::executor::Executor;
use fluxdb_core::types::{SeriesKey, WriteEntry, ts};
use tempfile::TempDir;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new()?;
    let db = DB::open(dir.path())?;

    println!("FluxDB Stock Price Example");
    println!("===========================");

    let base_ts = 1_700_000_000_000_000_000i64;
    let day_ns = 86_400_000_000_000i64;
    let tickers = [("AAPL", 180.0), ("GOOGL", 140.0), ("MSFT", 370.0)];

    // 30 days of daily OHLCV data.
    for day in 0..30i64 {
        let t = base_ts + day * day_ns;
        for (ticker, base_price) in &tickers {
            let key = SeriesKey::new("stocks").with_tag("ticker", *ticker);
            let drift = (day as f64 * 0.03).sin() * 5.0;
            let open  = base_price + drift;
            let close = open + (day as f64 * 0.07).cos() * 2.0;
            let high  = open.max(close) + 1.5;
            let low   = open.min(close) - 1.5;
            let vol   = 1_000_000.0 + (day as f64 * 1000.0);

            db.write(
                WriteEntry::new(key, t)
                    .with_field("open",   open)
                    .with_field("high",   high)
                    .with_field("low",    low)
                    .with_field("close",  close)
                    .with_field("volume", vol)
            )?;
        }
    }

    println!("Written 30 days × {} tickers = {} OHLCV bars", tickers.len(), 30 * tickers.len());

    let exec = Executor::new(&db);

    println!("\n30-day stats per ticker:");
    for (ticker, _) in tickers {
        let q_max = format!("SELECT max(high) FROM stocks WHERE ticker = '{ticker}'");
        let q_min = format!("SELECT min(low)  FROM stocks WHERE ticker = '{ticker}'");
        let r_max = exec.execute(&q_max)?;
        let r_min = exec.execute(&q_min)?;

        let get = |r: &fluxdb_core::types::QueryResult, k: &str| -> f64 {
            r.results.first()
                .and_then(|sr| sr.rows.first())
                .and_then(|row| row.fields.get(k))
                .and_then(|v| if let fluxdb_core::types::Value::Float(f) = v { Some(*f) } else { None })
                .unwrap_or(0.0)
        };

        println!("  {ticker}: high={:.2}  low={:.2}",
            get(&r_max, "max"),
            get(&r_min, "min"));
    }

    // Count rows returned by a range query.
    let q_range = format!(
        "SELECT close FROM stocks WHERE time > {} AND time < {} AND ticker = 'AAPL'",
        base_ts, base_ts + 15 * day_ns
    );
    let result = exec.execute(&q_range)?;
    let count: usize = result.results.iter().map(|r| r.rows.len()).sum();
    println!("\nAAPL rows in first 15 days: {count}");

    println!("\nSeries in DB: {}", db.series().len());
    Ok(())
}
