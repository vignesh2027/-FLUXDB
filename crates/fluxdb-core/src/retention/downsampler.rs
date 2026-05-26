//! Downsampling: aggregate raw rows into lower-resolution summary rows.

use std::collections::BTreeMap;

use crate::types::{SeriesKey, Timestamp, Value, WriteEntry};
use crate::db::DB;
use crate::error::FluxResult;
use crate::retention::policy::RetentionTier;

/// Downsample a series over [start, end) at the given resolution and write
/// the aggregate rows back under the same series key.
pub fn downsample_series(
    db: &DB,
    series: &SeriesKey,
    tier: &RetentionTier,
    start: Timestamp,
    end: Timestamp,
) -> FluxResult<usize> {
    if tier.resolution == 0 { return Ok(0); }

    let raw = db.scan(series, start, end)?;
    if raw.is_empty() { return Ok(0); }

    // Bucket by resolution window.
    let mut buckets: BTreeMap<Timestamp, Vec<f64>> = BTreeMap::new();
    for row in &raw {
        let bucket = (row.timestamp / tier.resolution) * tier.resolution;
        let vals = buckets.entry(bucket).or_default();
        for v in &row.values {
            if let Some(f) = v { vals.push(*f); }
        }
    }

    let mut written = 0usize;
    for (bucket_ts, vals) in &buckets {
        if vals.is_empty() { continue; }
        let avg = vals.iter().sum::<f64>() / vals.len() as f64;
        let min = vals.iter().cloned().fold(f64::INFINITY, f64::min);
        let max = vals.iter().cloned().fold(f64::NEG_INFINITY, f64::max);
        let count = vals.len() as f64;

        let entry = WriteEntry::new(series.clone(), *bucket_ts)
            .with_field("avg",   avg)
            .with_field("min",   min)
            .with_field("max",   max)
            .with_field("count", count);
        db.write(entry)?;
        written += 1;
    }

    Ok(written)
}

/// Downsample all series matching any policy tier.
pub fn run_downsampling(db: &DB, tier: &RetentionTier, now: Timestamp) -> FluxResult<usize> {
    if tier.raw_duration == 0 || tier.resolution == 0 { return Ok(0); }
    let cutoff = now - tier.raw_duration;
    let start = i64::MIN;
    let end = cutoff;

    let mut total = 0usize;
    for series in db.series() {
        total += downsample_series(db, &series, tier, start, end)?;
    }
    Ok(total)
}

/// Calculate the number of full downsampled buckets in [start, end).
#[allow(dead_code)]
pub fn bucket_count(start: Timestamp, end: Timestamp, resolution: i64) -> usize {
    if resolution <= 0 || end <= start { return 0; }
    ((end - start) / resolution) as usize
}
