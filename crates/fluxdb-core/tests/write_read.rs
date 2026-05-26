//! Integration tests for write and read operations.

use fluxdb_core::db::DB;
use fluxdb_core::types::{SeriesKey, WriteEntry, ts};
use tempfile::TempDir;

fn mk_db() -> (TempDir, DB) {
    let dir = TempDir::new().unwrap();
    let db = DB::open(dir.path()).unwrap();
    (dir, db)
}

#[test]
fn write_and_scan_single_series() {
    let (_dir, db) = mk_db();
    let now = ts::now();
    let key = SeriesKey::new("cpu");

    for i in 0..10i64 {
        db.write(WriteEntry::new(key.clone(), now + i).with_field("usage", i as f64 * 0.1)).unwrap();
    }

    let rows = db.scan(&key, now, now + 10).unwrap();
    assert_eq!(rows.len(), 10);
    assert!((rows[0].timestamp - now).abs() < 2);
}

#[test]
fn write_multiple_series_independent() {
    let (_dir, db) = mk_db();
    let now = ts::now();

    let cpu = SeriesKey::new("cpu");
    let mem = SeriesKey::new("mem");

    for i in 0..5i64 {
        db.write(WriteEntry::new(cpu.clone(), now + i).with_field("v", i as f64)).unwrap();
        db.write(WriteEntry::new(mem.clone(), now + i).with_field("v", 1000.0 + i as f64)).unwrap();
    }

    let cpu_rows = db.scan(&cpu, now, now + 5).unwrap();
    let mem_rows = db.scan(&mem, now, now + 5).unwrap();
    assert_eq!(cpu_rows.len(), 5);
    assert_eq!(mem_rows.len(), 5);
}

#[test]
fn scan_with_time_bounds() {
    let (_dir, db) = mk_db();
    let now = ts::now();
    let key = SeriesKey::new("t");

    for i in 0..20i64 {
        db.write(WriteEntry::new(key.clone(), now + i).with_field("v", i as f64)).unwrap();
    }

    // Scan only [5, 15)
    let rows = db.scan(&key, now + 5, now + 15).unwrap();
    assert_eq!(rows.len(), 10);
    assert!(rows.iter().all(|r| r.timestamp >= now + 5 && r.timestamp < now + 15));
}

#[test]
fn write_batch_equals_individual_writes() {
    let dir1 = TempDir::new().unwrap();
    let dir2 = TempDir::new().unwrap();
    let db1 = DB::open(dir1.path()).unwrap();
    let db2 = DB::open(dir2.path()).unwrap();
    let now = ts::now();
    let key = SeriesKey::new("sensor");

    let entries: Vec<WriteEntry> = (0..100i64)
        .map(|i| WriteEntry::new(key.clone(), now + i).with_field("v", i as f64))
        .collect();

    // Individual writes to db1.
    for e in entries.clone() { db1.write(e).unwrap(); }
    // Batch write to db2.
    db2.write_batch(entries).unwrap();

    let r1 = db1.scan(&key, now, now + 100).unwrap();
    let r2 = db2.scan(&key, now, now + 100).unwrap();
    assert_eq!(r1.len(), r2.len());
}

#[test]
fn flush_and_reopen() {
    let dir = TempDir::new().unwrap();
    let now = ts::now();
    let key = SeriesKey::new("persist");

    {
        let db = DB::open(dir.path()).unwrap();
        for i in 0..50i64 {
            db.write(WriteEntry::new(key.clone(), now + i).with_field("v", i as f64)).unwrap();
        }
        db.flush().unwrap();
    }

    // Reopen and verify data is readable.
    let db2 = DB::open(dir.path()).unwrap();
    let rows = db2.scan(&key, now, now + 50).unwrap();
    assert_eq!(rows.len(), 50);
}

#[test]
fn tag_filtering_isolates_series() {
    let (_dir, db) = mk_db();
    let now = ts::now();

    let web01 = SeriesKey::new("cpu").with_tag("host", "web01");
    let web02 = SeriesKey::new("cpu").with_tag("host", "web02");

    for i in 0..5i64 {
        db.write(WriteEntry::new(web01.clone(), now + i).with_field("v", 1.0)).unwrap();
        db.write(WriteEntry::new(web02.clone(), now + i).with_field("v", 2.0)).unwrap();
    }

    let r1 = db.scan(&web01, now, now + 5).unwrap();
    let r2 = db.scan(&web02, now, now + 5).unwrap();
    assert_eq!(r1.len(), 5);
    assert_eq!(r2.len(), 5);
}
