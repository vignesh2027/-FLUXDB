use criterion::{criterion_group, criterion_main, Criterion};

use fluxdb_core::compression::codec::{compress_values, decompress_values};

fn bench_compress_timestamps(c: &mut Criterion) {
    let ns_per_sec: i64 = 1_000_000_000;
    let timestamps: Vec<f64> = (0..10_000).map(|i| (1_700_000_000i64 * ns_per_sec + i * ns_per_sec) as f64).collect();

    c.bench_function("compress_10k_timestamps", |b| {
        b.iter(|| {
            let compressed = compress_values(&timestamps).unwrap();
            criterion::black_box(compressed.len());
        });
    });
}

fn bench_compress_floats(c: &mut Criterion) {
    let values: Vec<f64> = (0..10_000).map(|i| 20.0 + (i as f64) * 0.001).collect();

    c.bench_function("compress_10k_floats", |b| {
        b.iter(|| {
            let compressed = compress_values(&values).unwrap();
            criterion::black_box(compressed.len());
        });
    });
}

fn bench_compress_fastalp_telemetry(c: &mut Criterion) {
    let values: Vec<f64> = (0..10_000).map(|i| 20.0 + (i % 100) as f64 * 0.01).collect();

    c.bench_function("compress_10k_fastalp_telemetry", |b| {
        b.iter(|| {
            let compressed = compress_values(&values).unwrap();
            criterion::black_box(compressed.len());
        });
    });
}

fn bench_round_trip(c: &mut Criterion) {
    let values: Vec<f64> = (0..10_000).map(|i| i as f64 * 1.5).collect();
    let compressed = compress_values(&values).unwrap();

    c.bench_function("decompress_10k", |b| {
        b.iter(|| {
            let decompressed = decompress_values(&compressed).unwrap();
            criterion::black_box(decompressed.len());
        });
    });
}

criterion_group!(
    benches,
    bench_compress_timestamps,
    bench_compress_floats,
    bench_compress_fastalp_telemetry,
    bench_round_trip
);
criterion_main!(benches);
