use criterion::{criterion_group, criterion_main, Criterion, BenchmarkId, Throughput};
use tempfile::TempDir;

use fluxdb_core::db::DB;
use fluxdb_core::types::{SeriesKey, WriteEntry, ts};

fn bench_single_write(c: &mut Criterion) {
    let dir = TempDir::new().unwrap();
    let db = DB::open(dir.path()).unwrap();
    let now = ts::now();

    c.bench_function("single_write", |b| {
        let mut i = 0i64;
        b.iter(|| {
            db.write(
                WriteEntry::new(SeriesKey::new("cpu"), now + i)
                    .with_field("usage", i as f64 * 0.01)
            ).unwrap();
            i += 1;
        });
    });
}

fn bench_batch_writes(c: &mut Criterion) {
    let mut group = c.benchmark_group("batch_write");

    for batch_size in [100usize, 1_000, 10_000] {
        group.throughput(Throughput::Elements(batch_size as u64));
        group.bench_with_input(
            BenchmarkId::from_parameter(batch_size),
            &batch_size,
            |b, &size| {
                let dir = TempDir::new().unwrap();
                let db = DB::open(dir.path()).unwrap();
                let base = ts::now();
                b.iter(|| {
                    let entries: Vec<WriteEntry> = (0..size as i64)
                        .map(|i| WriteEntry::new(SeriesKey::new("cpu"), base + i)
                            .with_field("usage", i as f64 * 0.001))
                        .collect();
                    db.write_batch(entries).unwrap();
                });
            },
        );
    }
    group.finish();
}

fn bench_scan(c: &mut Criterion) {
    let dir = TempDir::new().unwrap();
    let db = DB::open(dir.path()).unwrap();
    let base = ts::now();

    // Pre-populate 100k rows
    let entries: Vec<WriteEntry> = (0..100_000i64)
        .map(|i| WriteEntry::new(SeriesKey::new("metrics"), base + i)
            .with_field("v", i as f64))
        .collect();
    db.write_batch(entries).unwrap();

    let key = SeriesKey::new("metrics");
    c.bench_function("scan_100k", |b| {
        b.iter(|| {
            let rows = db.scan(&key, base, base + 100_000).unwrap();
            criterion::black_box(rows.len());
        });
    });
}

criterion_group!(benches, bench_single_write, bench_batch_writes, bench_scan);
criterion_main!(benches);
