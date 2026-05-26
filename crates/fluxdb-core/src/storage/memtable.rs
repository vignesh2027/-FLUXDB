/// MemTable — in-memory write buffer.
///
/// All incoming writes land here first (after the WAL).  When the table
/// reaches `capacity_bytes` the engine flushes it to an immutable Segment
/// file on disk and resets.
///
/// Layout:
///   series_key → BTreeMap<Timestamp, BTreeMap<field, Value>>
///
/// `BTreeMap` gives us:
///   - O(log n) insert
///   - O(log n + k) range scan (key-ordered, no seek needed)
///   - Deterministic iteration order for segment writes
use std::collections::BTreeMap;
use std::ops::Bound;

use parking_lot::RwLock;

use crate::error::{FluxError, FluxResult};
use crate::types::{SeriesKey, Timestamp, Value, WriteEntry};

// ── per-series table ──────────────────────────────────────────────────────────

/// All data for a single series held in memory.
///
/// Inner map: timestamp → { field → value }
type SeriesMap = BTreeMap<Timestamp, BTreeMap<String, Value>>;

// ── MemTable ──────────────────────────────────────────────────────────────────

/// Thread-safe in-memory write buffer.
///
/// `RwLock` from `parking_lot` gives:
///   - Many concurrent readers (query path)
///   - Exclusive writer (write path, flush)
pub struct MemTable {
    inner: RwLock<MemTableInner>,
    /// Maximum bytes before the engine should flush. Soft limit — a single
    /// oversized write can push past it; the engine checks after each write.
    pub capacity_bytes: usize,
}

struct MemTableInner {
    /// series key (canonical string) → time-ordered rows
    data: BTreeMap<String, SeriesMap>,
    /// Running estimate of memory usage in bytes.
    size_bytes: usize,
    /// Total number of data points currently held.
    point_count: u64,
}

impl MemTable {
    /// Create a new, empty MemTable with the given byte capacity.
    pub fn new(capacity_bytes: usize) -> Self {
        Self {
            inner: RwLock::new(MemTableInner {
                data: BTreeMap::new(),
                size_bytes: 0,
                point_count: 0,
            }),
            capacity_bytes,
        }
    }

    // ── writes ────────────────────────────────────────────────────────────────

    /// Insert a `WriteEntry` (one or more fields at one timestamp).
    ///
    /// Returns the new estimated size in bytes so the caller can decide
    /// whether to trigger a flush.
    pub fn insert(&self, entry: &WriteEntry) -> FluxResult<usize> {
        if entry.fields.is_empty() {
            return Err(FluxError::Other(
                "WriteEntry must contain at least one field".into(),
            ));
        }

        let key = entry.series.to_string_key();
        let mut inner = self.inner.write();

        // Compute deltas in a block so all borrows into `inner.data` are
        // dropped before we touch `inner.size_bytes` / `inner.point_count`.
        // (RwLockWriteGuard goes through DerefMut so Rust can't split fields.)
        let (size_delta, count_delta) = {
            let series = inner.data.entry(key.clone()).or_default();
            let is_new_series = series.is_empty();
            let row = series.entry(entry.timestamp).or_default();

            let mut sz: usize = 0;
            let mut cnt: u64  = 0;

            for (field, value) in &entry.fields {
                if !row.contains_key(field) {
                    sz  += field.len() + 8 + value_size(value);
                    cnt += 1;
                }
                row.insert(field.clone(), value.clone());
            }

            if is_new_series {
                sz += key.len();
            }

            (sz, cnt)
        };

        inner.size_bytes  += size_delta;
        inner.point_count += count_delta;

        Ok(inner.size_bytes)
    }

    // ── reads ─────────────────────────────────────────────────────────────────

    /// Scan a series within `[start, end)` and return matching rows sorted by
    /// timestamp ascending.
    pub fn scan(
        &self,
        series: &SeriesKey,
        start: Timestamp,
        end: Timestamp,
    ) -> Vec<MemRow> {
        let key = series.to_string_key();
        let inner = self.inner.read();

        let series_map = match inner.data.get(&key) {
            Some(m) => m,
            None => return Vec::new(),
        };

        series_map
            .range((Bound::Included(start), Bound::Excluded(end)))
            .map(|(&ts, fields)| MemRow {
                timestamp: ts,
                fields: fields.clone(),
            })
            .collect()
    }

    /// Return the latest value for a field in a series (most recent timestamp).
    pub fn latest(
        &self,
        series: &SeriesKey,
        field: &str,
    ) -> Option<(Timestamp, Value)> {
        let key = series.to_string_key();
        let inner = self.inner.read();
        let series_map = inner.data.get(&key)?;

        // BTreeMap::iter() is ascending, so use rev().
        for (&ts, fields) in series_map.iter().rev() {
            if let Some(v) = fields.get(field) {
                return Some((ts, v.clone()));
            }
        }
        None
    }

    /// List all series keys currently held in the MemTable.
    pub fn series_keys(&self) -> Vec<SeriesKey> {
        let inner = self.inner.read();
        inner
            .data
            .keys()
            .map(|s| SeriesKey::parse(s))
            .collect()
    }

    // ── metadata ──────────────────────────────────────────────────────────────

    /// Estimated memory usage in bytes.
    pub fn size_bytes(&self) -> usize {
        self.inner.read().size_bytes
    }

    /// Total number of (timestamp, field) points held.
    pub fn point_count(&self) -> u64 {
        self.inner.read().point_count
    }

    /// `true` if the table has reached or exceeded `capacity_bytes`.
    pub fn is_full(&self) -> bool {
        self.inner.read().size_bytes >= self.capacity_bytes
    }

    /// `true` if no data has been written yet.
    pub fn is_empty(&self) -> bool {
        self.inner.read().data.is_empty()
    }

    // ── flush support ─────────────────────────────────────────────────────────

    /// Drain the MemTable, returning all series data sorted by key then
    /// timestamp.  Used by the flush path to write Segment files.
    ///
    /// After this call the MemTable is empty and size is reset to zero.
    pub fn drain(&self) -> Vec<SeriesDump> {
        let mut inner = self.inner.write();
        let data = std::mem::take(&mut inner.data);
        inner.size_bytes = 0;
        inner.point_count = 0;

        data.into_iter()
            .map(|(key, rows)| SeriesDump {
                series: SeriesKey::parse(&key),
                rows: rows
                    .into_iter()
                    .map(|(ts, fields)| MemRow { timestamp: ts, fields })
                    .collect(),
            })
            .collect()
    }
}

// ── helper types ──────────────────────────────────────────────────────────────

/// One point returned from a MemTable scan.
#[derive(Debug, Clone)]
pub struct MemRow {
    pub timestamp: Timestamp,
    pub fields: BTreeMap<String, Value>,
}

/// All rows for one series, produced by `MemTable::drain()`.
#[derive(Debug)]
pub struct SeriesDump {
    pub series: SeriesKey,
    /// Rows sorted ascending by timestamp (BTreeMap drain order).
    pub rows: Vec<MemRow>,
}

// ── byte-size estimator ────────────────────────────────────────────────────────

/// Rough in-memory size estimate for a single `Value`.
fn value_size(v: &Value) -> usize {
    match v {
        Value::Float(_) | Value::Integer(_) => 8,
        Value::Boolean(_) => 1,
        Value::Text(s) => s.len() + std::mem::size_of::<String>(),
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{ts, Value, WriteEntry};

    fn entry(measurement: &str, ts: Timestamp, field: &str, val: f64) -> WriteEntry {
        WriteEntry::new(SeriesKey::new(measurement), ts)
            .with_field(field, val)
    }

    #[test]
    fn insert_and_scan() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let now = ts::now();

        mem.insert(&entry("cpu", now,       "usage", 0.5)).unwrap();
        mem.insert(&entry("cpu", now + 100, "usage", 0.6)).unwrap();
        mem.insert(&entry("cpu", now + 200, "usage", 0.7)).unwrap();

        let rows = mem.scan(&SeriesKey::new("cpu"), now, now + 200);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].timestamp, now);
        assert_eq!(rows[1].timestamp, now + 100);
    }

    #[test]
    fn scan_empty_series_returns_empty() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let rows = mem.scan(&SeriesKey::new("missing"), 0, i64::MAX);
        assert!(rows.is_empty());
    }

    #[test]
    fn latest_returns_most_recent() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let now = ts::now();
        mem.insert(&entry("temp", now,       "c", 20.0)).unwrap();
        mem.insert(&entry("temp", now + 500, "c", 21.5)).unwrap();

        let (ts_out, val) = mem.latest(&SeriesKey::new("temp"), "c").unwrap();
        assert_eq!(ts_out, now + 500);
        assert_eq!(val, Value::Float(21.5));
    }

    #[test]
    fn is_full_triggered_by_capacity() {
        // Very small capacity to trigger quickly.
        let mem = MemTable::new(1);
        assert!(!mem.is_full());
        mem.insert(&entry("x", ts::now(), "v", 1.0)).unwrap();
        assert!(mem.is_full());
    }

    #[test]
    fn drain_clears_table() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let now = ts::now();
        mem.insert(&entry("a", now,       "v", 1.0)).unwrap();
        mem.insert(&entry("b", now + 10,  "v", 2.0)).unwrap();

        let dumps = mem.drain();
        assert_eq!(dumps.len(), 2);
        assert!(mem.is_empty());
        assert_eq!(mem.size_bytes(), 0);
        assert_eq!(mem.point_count(), 0);
    }

    #[test]
    fn drain_rows_sorted_ascending() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let now = ts::now();
        // Insert out of order.
        mem.insert(&entry("cpu", now + 200, "v", 3.0)).unwrap();
        mem.insert(&entry("cpu", now,       "v", 1.0)).unwrap();
        mem.insert(&entry("cpu", now + 100, "v", 2.0)).unwrap();

        let mut dumps = mem.drain();
        let rows = &mut dumps[0].rows;
        let ts_vals: Vec<_> = rows.iter().map(|r| r.timestamp).collect();
        assert_eq!(ts_vals, vec![now, now + 100, now + 200]);
    }

    #[test]
    fn multi_field_write_entry() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let now = ts::now();
        let e = WriteEntry::new(SeriesKey::new("cpu"), now)
            .with_field("usage", 0.82f64)
            .with_field("idle",  0.18f64);
        mem.insert(&e).unwrap();

        let rows = mem.scan(&SeriesKey::new("cpu"), now, now + 1);
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].fields.len(), 2);
    }

    #[test]
    fn empty_entry_rejected() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let e = WriteEntry::new(SeriesKey::new("cpu"), ts::now());
        assert!(matches!(mem.insert(&e), Err(FluxError::Other(_))));
    }

    #[test]
    fn point_count_tracks_correctly() {
        let mem = MemTable::new(64 * 1024 * 1024);
        let now = ts::now();
        mem.insert(&entry("a", now,      "v", 1.0)).unwrap();
        mem.insert(&entry("a", now + 1,  "v", 2.0)).unwrap();
        mem.insert(&entry("b", now,      "v", 3.0)).unwrap();
        assert_eq!(mem.point_count(), 3);
    }
}
