//! Concurrent write/read stress tests.

use std::sync::Arc;
use std::thread;

use fluxdb_core::db::DB;
use fluxdb_core::types::{SeriesKey, WriteEntry, ts};
use tempfile::TempDir;

#[test]
fn concurrent_writers_no_data_loss() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(DB::open(dir.path()).unwrap());
    let base = ts::now();
    let threads = 8;
    let per_thread = 500i64;

    let handles: Vec<_> = (0..threads).map(|t| {
        let db = db.clone();
        thread::spawn(move || {
            let key = SeriesKey::new("stress").with_tag("thread", &t.to_string());
            for i in 0..per_thread {
                db.write(
                    WriteEntry::new(key.clone(), base + t as i64 * 10_000 + i)
                        .with_field("v", (t * 1000 + i) as f64)
                ).unwrap();
            }
        })
    }).collect();

    for h in handles { h.join().unwrap(); }

    let total: usize = (0..threads).map(|t| {
        let key = SeriesKey::new("stress").with_tag("thread", &t.to_string());
        db.scan(&key, base, base + (threads as i64 + 1) * 10_000).unwrap().len()
    }).sum();

    assert_eq!(total as i64, threads as i64 * per_thread);
}

#[test]
fn concurrent_read_write() {
    let dir = TempDir::new().unwrap();
    let db = Arc::new(DB::open(dir.path()).unwrap());
    let base = ts::now();
    let key = SeriesKey::new("rw_test");

    // Pre-seed
    for i in 0..100i64 {
        db.write(WriteEntry::new(key.clone(), base + i).with_field("v", i as f64)).unwrap();
    }

    let db_w = db.clone();
    let key_w = key.clone();
    let writer = thread::spawn(move || {
        for i in 100..200i64 {
            db_w.write(WriteEntry::new(key_w.clone(), base + i).with_field("v", i as f64)).unwrap();
        }
    });

    let db_r = db.clone();
    let key_r = key.clone();
    let reader = thread::spawn(move || {
        for _ in 0..50 {
            let _ = db_r.scan(&key_r, base, base + 200).unwrap();
        }
    });

    writer.join().unwrap();
    reader.join().unwrap();

    let rows = db.scan(&key, base, base + 200).unwrap();
    assert!(rows.len() >= 100); // at least the pre-seeded rows
}
