//! Integration tests for the FluxQL query engine.

use fluxdb_core::db::DB;
use fluxdb_core::query::executor::Executor;
use fluxdb_core::types::{SeriesKey, WriteEntry, ts};
use tempfile::TempDir;

fn setup_cpu_db() -> (TempDir, DB) {
    let dir = TempDir::new().unwrap();
    let db = DB::open(dir.path()).unwrap();
    let now = ts::now();

    for i in 0..100i64 {
        db.write(
            WriteEntry::new(SeriesKey::new("cpu"), now + i)
                .with_field("usage", i as f64),
        ).unwrap();
    }
    (dir, db)
}

#[test]
fn select_all_returns_rows() {
    let (_dir, db) = setup_cpu_db();
    let exec = Executor::new(&db);
    let result = exec.execute("SELECT usage FROM cpu").unwrap();
    assert!(!result.results.is_empty());
    assert!(!result.results[0].rows.is_empty());
}

#[test]
fn aggregate_avg_produces_single_value() {
    let (_dir, db) = setup_cpu_db();
    let exec = Executor::new(&db);
    let result = exec.execute("SELECT avg(usage) FROM cpu").unwrap();
    assert!(!result.results.is_empty());
    assert!(!result.results[0].rows.is_empty());
}

#[test]
fn aggregate_sum_min_max() {
    let dir = TempDir::new().unwrap();
    let db = DB::open(dir.path()).unwrap();
    let now = ts::now();

    for i in 1..=10i64 {
        db.write(WriteEntry::new(SeriesKey::new("t"), now + i)
            .with_field("v", i as f64)).unwrap();
    }

    let exec = Executor::new(&db);

    // Column names are the field name "v" unless aliased.
    let r_sum = exec.execute("SELECT sum(v) AS total FROM t").unwrap();
    let r_min = exec.execute("SELECT min(v) AS minimum FROM t").unwrap();
    let r_max = exec.execute("SELECT max(v) AS maximum FROM t").unwrap();

    let get_val = |r: &fluxdb_core::types::QueryResult, key: &str| -> Option<f64> {
        r.results.first()?.rows.first()?.fields.get(key)
            .and_then(|v| if let fluxdb_core::types::Value::Float(f) = v { Some(*f) } else { None })
    };

    assert_eq!(get_val(&r_sum, "total"),   Some(55.0));
    assert_eq!(get_val(&r_min, "minimum"), Some(1.0));
    assert_eq!(get_val(&r_max, "maximum"), Some(10.0));
}

#[test]
fn limit_and_offset_work() {
    let (_dir, db) = setup_cpu_db();
    let exec = Executor::new(&db);

    let r_limit = exec.execute("SELECT usage FROM cpu LIMIT 10").unwrap();
    let r_offset = exec.execute("SELECT usage FROM cpu LIMIT 10 OFFSET 5").unwrap();

    let count_limit  = r_limit.results.iter().map(|r| r.rows.len()).sum::<usize>();
    let count_offset = r_offset.results.iter().map(|r| r.rows.len()).sum::<usize>();

    assert_eq!(count_limit, 10);
    assert_eq!(count_offset, 10);
}

#[test]
fn time_range_filters_rows() {
    let dir = TempDir::new().unwrap();
    let db = DB::open(dir.path()).unwrap();
    let base = 1_700_000_000_000_000_000i64; // fixed timestamp

    for i in 0..100i64 {
        db.write(WriteEntry::new(SeriesKey::new("cpu"), base + i)
            .with_field("v", i as f64)).unwrap();
    }

    let exec = Executor::new(&db);
    let q = format!("SELECT v FROM cpu WHERE time > {} AND time < {}", base + 10, base + 20);
    let result = exec.execute(&q).unwrap();

    let total: usize = result.results.iter().map(|r| r.rows.len()).sum();
    assert_eq!(total, 9, "expected 9 rows between time > base+10 and time < base+20");
}

#[test]
fn tag_filter_eq() {
    let dir = TempDir::new().unwrap();
    let db = DB::open(dir.path()).unwrap();
    let now = ts::now();

    let web = SeriesKey::new("cpu").with_tag("host", "web01");
    let db_key = SeriesKey::new("cpu").with_tag("host", "db01");

    for i in 0..5i64 {
        db.write(WriteEntry::new(web.clone(), now + i).with_field("v", 1.0)).unwrap();
        db.write(WriteEntry::new(db_key.clone(), now + i).with_field("v", 2.0)).unwrap();
    }

    let exec = Executor::new(&db);
    let result = exec.execute("SELECT v FROM cpu WHERE host = 'web01'").unwrap();
    assert_eq!(result.results.len(), 1);
    assert!(!result.results[0].rows.is_empty());
}

#[test]
fn order_desc_reverses_results() {
    let (_dir, db) = setup_cpu_db();
    let exec = Executor::new(&db);

    let asc  = exec.execute("SELECT usage FROM cpu ORDER BY time ASC  LIMIT 5").unwrap();
    let desc = exec.execute("SELECT usage FROM cpu ORDER BY time DESC LIMIT 5").unwrap();

    let asc_ts:  Vec<i64> = asc.results[0].rows.iter().map(|r| r.timestamp).collect();
    let desc_ts: Vec<i64> = desc.results[0].rows.iter().map(|r| r.timestamp).collect();

    // asc should be monotonically non-decreasing, desc non-increasing
    for w in asc_ts.windows(2)  { assert!(w[0] <= w[1]); }
    for w in desc_ts.windows(2) { assert!(w[0] >= w[1]); }
}
