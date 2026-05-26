//! Example: IoT sensor data — temperature, humidity, pressure from multiple devices.
//!
//! Run with: cargo run --example iot_sensors

use fluxdb_core::db::DB;
use fluxdb_core::query::executor::Executor;
use fluxdb_core::types::{SeriesKey, WriteEntry, ts};
use tempfile::TempDir;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = TempDir::new()?;
    let db = DB::open(dir.path())?;

    println!("FluxDB IoT Sensor Example");
    println!("==========================");

    let now = ts::now();
    let devices = [
        ("device_01", "building_a", "floor_1"),
        ("device_02", "building_a", "floor_2"),
        ("device_03", "building_b", "floor_1"),
    ];

    // Write 1 hour of sensor data at 5-minute intervals.
    let interval_ns = 5 * 60 * 1_000_000_000i64;
    let points = 12; // 1 hour

    for i in 0..points as i64 {
        let t = now + i * interval_ns;
        for (device, building, floor) in devices {
            let temp = SeriesKey::new("temperature")
                .with_tag("device", device)
                .with_tag("building", building)
                .with_tag("floor", floor);
            let hum = SeriesKey::new("humidity")
                .with_tag("device", device)
                .with_tag("building", building);

            let temp_c = 22.0 + (i as f64 * 0.1).sin() * 3.0;
            let rh = 50.0 + (i as f64 * 0.05).cos() * 5.0;

            db.write(WriteEntry::new(temp, t).with_field("celsius", temp_c).with_field("fahrenheit", temp_c * 9.0/5.0 + 32.0))?;
            db.write(WriteEntry::new(hum, t).with_field("percent", rh))?;
        }
    }

    println!("Ingested {} devices × {} intervals × 2 sensors = {} points",
        devices.len(), points, devices.len() * points * 2);

    let exec = Executor::new(&db);

    // Avg temperature per device.
    println!("\nAverage temperature per device:");
    for (device, _, _) in devices {
        let q = format!("SELECT avg(celsius) FROM temperature WHERE device = '{device}'");
        let r = exec.execute(&q)?;
        if let Some(row) = r.results.first().and_then(|sr| sr.rows.first()) {
            if let Some(fluxdb_core::types::Value::Float(v)) = row.fields.get("avg") {
                println!("  {device}: {v:.2}°C");
            }
        }
    }

    // 30-minute windowed average (EVERY 30m).
    println!("\nHumidity per 30m bucket:");
    let q = format!(
        "SELECT avg(percent) FROM humidity WHERE time > {} EVERY {}",
        now - 1,
        30 * 60 * 1_000_000_000i64
    );
    let r = exec.execute(&q)?;
    for sr in &r.results {
        let device = sr.series.tags.get("device").map(|s| s.as_str()).unwrap_or("?");
        println!("  {device}: {} buckets", sr.rows.len());
    }

    println!("\nTotal series: {}", db.series().len());
    Ok(())
}
