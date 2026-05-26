//! Top-level `DB` struct — the public API for FluxDB.
//!
//! ```rust,no_run
//! use fluxdb_core::db::DB;
//! use fluxdb_core::types::{SeriesKey, WriteEntry, ts};
//!
//! let db = DB::open("./data").unwrap();
//! db.write(WriteEntry::new(SeriesKey::new("cpu"), ts::now()).with_field("usage", 0.82f64)).unwrap();
//! ```

use std::path::Path;
use std::sync::Arc;

use crate::error::FluxResult;
use crate::storage::engine::{Engine, EngineConfig};
use crate::storage::segment::SegmentMeta;
use crate::storage::segment_reader::SegmentRow;
use crate::types::{SeriesKey, Timestamp, WriteEntry};

/// FluxDB handle. Cheap to clone — backed by `Arc`.
#[derive(Clone)]
pub struct DB {
    engine: Arc<Engine>,
}

impl DB {
    /// Open or create a database at `path`.
    pub fn open(path: impl AsRef<Path>) -> FluxResult<Self> {
        let engine = Engine::open(EngineConfig::new(path))?;
        Ok(Self { engine })
    }

    /// Open with custom configuration.
    pub fn open_with_config(config: EngineConfig) -> FluxResult<Self> {
        Ok(Self { engine: Engine::open(config)? })
    }

    /// Write a single data point.
    pub fn write(&self, entry: WriteEntry) -> FluxResult<()> {
        self.engine.write(entry)
    }

    /// Write many data points efficiently.
    pub fn write_batch(&self, entries: Vec<WriteEntry>) -> FluxResult<()> {
        self.engine.write_batch(entries)
    }

    /// Flush the MemTable to disk. Returns the new segment metadata.
    pub fn flush(&self) -> FluxResult<Vec<SegmentMeta>> {
        self.engine.flush()
    }

    /// Force WAL fsync without flushing the MemTable.
    pub fn sync(&self) -> FluxResult<()> {
        self.engine.sync()
    }

    /// Raw time-range scan — returns rows from MemTable + segments.
    pub fn scan(
        &self,
        series: &SeriesKey,
        start: Timestamp,
        end: Timestamp,
    ) -> FluxResult<Vec<SegmentRow>> {
        self.engine.scan(series, start, end)
    }

    /// All series currently tracked by the database.
    pub fn series(&self) -> Vec<SeriesKey> {
        let mut keys = self.engine.index().series_keys();
        let mem_keys = self.engine.memtable().series_keys();
        for k in mem_keys {
            if !keys.contains(&k) { keys.push(k); }
        }
        keys
    }

    /// Internal engine reference for query executor.
    pub(crate) fn engine_ref(&self) -> &Engine {
        &self.engine
    }

    /// Estimated total number of data points (MemTable + segments).
    pub fn point_count(&self) -> u64 {
        let mem = self.engine.memtable().point_count();
        let seg: u64 = self.engine.index()
            .all_paths()
            .len() as u64; // rough proxy
        mem + seg
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SeriesKey, ts};
    use tempfile::TempDir;

    #[test]
    fn open_write_scan() {
        let dir = TempDir::new().unwrap();
        let db = DB::open(dir.path()).unwrap();
        let now = ts::now();

        db.write(WriteEntry::new(SeriesKey::new("cpu"), now).with_field("v", 1.0f64)).unwrap();
        db.write(WriteEntry::new(SeriesKey::new("cpu"), now + 1).with_field("v", 2.0f64)).unwrap();

        let rows = db.scan(&SeriesKey::new("cpu"), now, now + 2).unwrap();
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn flush_creates_segment() {
        let dir = TempDir::new().unwrap();
        let db = DB::open(dir.path()).unwrap();
        let now = ts::now();
        for i in 0..5i64 {
            db.write(WriteEntry::new(SeriesKey::new("t"), now + i).with_field("v", i as f64)).unwrap();
        }
        let segs = db.flush().unwrap();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].row_count, 5);
    }

    #[test]
    fn series_list() {
        let dir = TempDir::new().unwrap();
        let db = DB::open(dir.path()).unwrap();
        let now = ts::now();
        db.write(WriteEntry::new(SeriesKey::new("a"), now).with_field("v", 1.0f64)).unwrap();
        db.write(WriteEntry::new(SeriesKey::new("b"), now).with_field("v", 2.0f64)).unwrap();
        let series = db.series();
        assert_eq!(series.len(), 2);
    }
}
