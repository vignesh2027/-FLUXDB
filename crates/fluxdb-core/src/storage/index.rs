//! In-memory segment index — maps series keys to their on-disk segment files.
//!
//! The engine consults this index on every read to find which segments
//! overlap the requested time range without opening any files.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use parking_lot::RwLock;

use crate::error::{FluxError, FluxResult};
use crate::storage::segment::{SegmentFile, SegmentMeta};
use crate::types::{SeriesKey, Timestamp, TimeRange};

/// Thread-safe in-memory index of all known segment files.
pub struct SegmentIndex {
    /// series canonical string → list of segment metas (any order).
    inner: RwLock<HashMap<String, Vec<SegmentMeta>>>,
}

impl SegmentIndex {
    pub fn new() -> Self {
        Self { inner: RwLock::new(HashMap::new()) }
    }

    /// Scan `dir` for all `.seg` files and load their metadata into the index.
    pub fn load_from_dir(dir: impl AsRef<Path>) -> FluxResult<Self> {
        let dir = dir.as_ref();
        let idx = Self::new();

        if !dir.exists() {
            return Ok(idx);
        }

        for entry in std::fs::read_dir(dir).map_err(|e| FluxError::io_path(dir, e))? {
            let entry = entry.map_err(|e| FluxError::io_path(dir, e))?;
            let path = entry.path();
            if path.extension().and_then(|s| s.to_str()) == Some("seg") {
                match SegmentFile::open(&path) {
                    Ok(sf) => idx.insert(sf.meta),
                    Err(e) => {
                        tracing::warn!("skipping corrupt segment {:?}: {e}", path);
                    }
                }
            }
        }

        Ok(idx)
    }

    /// Add a newly flushed segment to the index.
    pub fn insert(&self, meta: SegmentMeta) {
        let key = meta.series.to_string_key();
        self.inner.write().entry(key).or_default().push(meta);
    }

    /// Remove a segment (e.g. after compaction replaces it).
    pub fn remove(&self, path: &Path) {
        let mut inner = self.inner.write();
        for metas in inner.values_mut() {
            metas.retain(|m| m.path != path);
        }
        inner.retain(|_, v| !v.is_empty());
    }

    /// Return all segment metas for `series` that overlap `[start, end)`.
    pub fn segments_for(&self, series: &SeriesKey, start: Timestamp, end: Timestamp)
        -> Vec<SegmentMeta>
    {
        let key = series.to_string_key();
        let inner = self.inner.read();
        inner
            .get(&key)
            .map(|metas| {
                metas.iter()
                    .filter(|m| m.contains_range(start, end))
                    .cloned()
                    .collect()
            })
            .unwrap_or_default()
    }

    /// All series keys currently tracked.
    pub fn series_keys(&self) -> Vec<SeriesKey> {
        self.inner.read()
            .keys()
            .map(|s| SeriesKey::parse(s))
            .collect()
    }

    /// Total number of segments across all series.
    pub fn segment_count(&self) -> usize {
        self.inner.read().values().map(|v| v.len()).sum()
    }

    /// All segment paths (for compaction, metrics, etc.).
    pub fn all_paths(&self) -> Vec<PathBuf> {
        self.inner.read()
            .values()
            .flat_map(|v| v.iter().map(|m| m.path.clone()))
            .collect()
    }
}

impl Default for SegmentIndex {
    fn default() -> Self { Self::new() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::memtable::{MemRow, SeriesDump};
    use crate::storage::segment_writer::SegmentWriter;
    use crate::types::{SeriesKey, Value};
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    fn write_seg(dir: &Path, name: &str, start: i64, n: usize) -> SegmentMeta {
        let rows = (0..n).map(|i| {
            let mut f = BTreeMap::new();
            f.insert("v".into(), Value::Float(i as f64));
            MemRow { timestamp: start + i as i64, fields: f }
        }).collect();
        let dump = SeriesDump { series: SeriesKey::new("cpu"), rows };
        let path = dir.join(name);
        SegmentWriter::new(&path).write(&dump).unwrap()
    }

    #[test]
    fn insert_and_query() {
        let dir = TempDir::new().unwrap();
        let idx = SegmentIndex::new();

        let m1 = write_seg(dir.path(), "a.seg", 0,   100);
        let m2 = write_seg(dir.path(), "b.seg", 200, 100);
        idx.insert(m1);
        idx.insert(m2);

        let segs = idx.segments_for(&SeriesKey::new("cpu"), 50, 150);
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].min_timestamp, 0);

        let all = idx.segments_for(&SeriesKey::new("cpu"), 0, 400);
        assert_eq!(all.len(), 2);
    }

    #[test]
    fn load_from_dir() {
        let dir = TempDir::new().unwrap();
        write_seg(dir.path(), "x.seg", 0, 10);
        write_seg(dir.path(), "y.seg", 100, 10);

        let idx = SegmentIndex::load_from_dir(dir.path()).unwrap();
        assert_eq!(idx.segment_count(), 2);
    }

    #[test]
    fn remove_segment() {
        let dir = TempDir::new().unwrap();
        let m = write_seg(dir.path(), "r.seg", 0, 10);
        let path = m.path.clone();
        let idx = SegmentIndex::new();
        idx.insert(m);
        assert_eq!(idx.segment_count(), 1);
        idx.remove(&path);
        assert_eq!(idx.segment_count(), 0);
    }
}
