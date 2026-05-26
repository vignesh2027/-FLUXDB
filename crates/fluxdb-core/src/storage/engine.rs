//! Storage engine — ties WAL, MemTable, and Segment files together.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use parking_lot::RwLock;

use crate::error::{FluxError, FluxResult};
use crate::storage::index::SegmentIndex;
use crate::storage::memtable::MemTable;
use crate::storage::segment::SegmentMeta;
use crate::storage::segment_reader::SegmentReader;
use crate::storage::segment_writer::{segment_path, SegmentWriter};
use crate::storage::wal::WalManager;
use crate::types::{SeriesKey, Timestamp, WriteEntry};

/// Default MemTable capacity: 64 MB.
const DEFAULT_MEMTABLE_BYTES: usize = 64 * 1024 * 1024;
/// Default WAL sync every 100 ms worth of bytes (~10 MB).
const DEFAULT_WAL_SYNC_THRESHOLD: u64 = 10 * 1024 * 1024;

pub struct EngineConfig {
    pub data_dir: PathBuf,
    pub memtable_capacity_bytes: usize,
    pub wal_sync_threshold_bytes: u64,
}

impl EngineConfig {
    pub fn new(data_dir: impl AsRef<Path>) -> Self {
        Self {
            data_dir: data_dir.as_ref().to_path_buf(),
            memtable_capacity_bytes: DEFAULT_MEMTABLE_BYTES,
            wal_sync_threshold_bytes: DEFAULT_WAL_SYNC_THRESHOLD,
        }
    }
}

/// Core storage engine. `Send + Sync` — wrap in `Arc` for shared use.
pub struct Engine {
    config: EngineConfig,
    wal: RwLock<WalManager>,
    mem: Arc<MemTable>,
    index: Arc<SegmentIndex>,
    seg_seq: AtomicU64,
    /// Sequence number of the last WAL entry confirmed in the MemTable.
    wal_seq: AtomicU64,
}

impl Engine {
    /// Open (or create) the engine at `config.data_dir`.
    pub fn open(config: EngineConfig) -> FluxResult<Arc<Self>> {
        std::fs::create_dir_all(&config.data_dir)
            .map_err(|e| FluxError::io_path(&config.data_dir, e))?;

        let wal_dir = config.data_dir.join("wal");
        let seg_dir = config.data_dir.join("segments");
        std::fs::create_dir_all(&seg_dir)
            .map_err(|e| FluxError::io_path(&seg_dir, e))?;

        // Load existing segments.
        let index = Arc::new(SegmentIndex::load_from_dir(&seg_dir)?);

        // Open WAL and replay any un-flushed entries.
        let (wal, replay) = WalManager::open(&wal_dir, config.wal_sync_threshold_bytes)?;

        let mem = Arc::new(MemTable::new(config.memtable_capacity_bytes));
        let wal_seq = AtomicU64::new(0);

        // Replay WAL entries into the MemTable.
        for entry in replay {
            let seq = mem.insert(&entry)?;
            wal_seq.store(seq as u64, Ordering::Relaxed);
        }

        // Determine next segment sequence from existing files.
        let max_seq = index
            .all_paths()
            .iter()
            .filter_map(|p| {
                p.file_name()?.to_str()?.split('-').next()?.parse::<u64>().ok()
            })
            .max()
            .unwrap_or(0);

        Ok(Arc::new(Self {
            config,
            wal: RwLock::new(wal),
            mem,
            index,
            seg_seq: AtomicU64::new(max_seq + 1),
            wal_seq,
        }))
    }

    /// Write a single entry: WAL first, then MemTable. Triggers flush if full.
    pub fn write(self: &Arc<Self>, entry: WriteEntry) -> FluxResult<()> {
        // WAL write (durable).
        let seq = self.wal.write().append(&entry)?;
        self.wal_seq.store(seq, Ordering::Relaxed);

        // MemTable write.
        let size = self.mem.insert(&entry)?;

        // Flush if over capacity.
        if size >= self.config.memtable_capacity_bytes {
            self.flush()?;
        }

        Ok(())
    }

    /// Write a batch of entries efficiently (single WAL lock acquisition).
    pub fn write_batch(self: &Arc<Self>, entries: Vec<WriteEntry>) -> FluxResult<()> {
        if entries.is_empty() {
            return Ok(());
        }
        let mut wal = self.wal.write();
        for entry in &entries {
            let seq = wal.append(entry)?;
            self.wal_seq.store(seq, Ordering::Relaxed);
            self.mem.insert(entry)?;
        }
        drop(wal);

        if self.mem.is_full() {
            self.flush()?;
        }
        Ok(())
    }

    /// Flush the MemTable to a segment file for each series.
    pub fn flush(self: &Arc<Self>) -> FluxResult<Vec<SegmentMeta>> {
        let dumps = self.mem.drain();
        if dumps.is_empty() {
            return Ok(Vec::new());
        }

        let seg_dir = self.config.data_dir.join("segments");
        let mut new_metas = Vec::with_capacity(dumps.len());

        for dump in &dumps {
            let seq = self.seg_seq.fetch_add(1, Ordering::Relaxed);
            let path = segment_path(&seg_dir, seq, &dump.series.to_string_key());
            let meta = SegmentWriter::new(&path).write(dump)?;
            self.index.insert(meta.clone());
            new_metas.push(meta);
        }

        // Rotate WAL now that data is safely on disk.
        let seq = self.wal_seq.load(Ordering::Relaxed);
        self.wal.write().rotate(seq)?;

        Ok(new_metas)
    }

    /// Force WAL sync without flushing the MemTable.
    pub fn sync(self: &Arc<Self>) -> FluxResult<()> {
        self.wal.write().sync()
    }

    /// Scan a series over `[start, end)` — MemTable + all overlapping segments.
    /// Returns rows merged and sorted by timestamp ascending.
    pub fn scan(
        &self,
        series: &SeriesKey,
        start: Timestamp,
        end: Timestamp,
    ) -> FluxResult<Vec<crate::storage::segment_reader::SegmentRow>> {
        use std::collections::BTreeMap;

        // MemTable rows.
        let mem_rows = self.mem.scan(series, start, end);

        // Segment rows (newest-to-oldest doesn't matter; we sort at the end).
        let seg_metas = self.index.segments_for(series, start, end);
        let mut seg_rows: Vec<crate::storage::segment_reader::SegmentRow> = Vec::new();

        for meta in &seg_metas {
            let reader = SegmentReader::open(&meta.path)?;
            let mut rows = reader.scan(start, end)?;
            seg_rows.append(&mut rows);
        }

        // Convert MemTable rows to SegmentRow format.
        // Build field_names from all segment metas.
        let field_names: Vec<String> = {
            let mut s: std::collections::BTreeSet<String> = Default::default();
            for meta in &seg_metas {
                for f in &meta.field_names { s.insert(f.clone()); }
            }
            for row in &mem_rows {
                for f in row.fields.keys() { s.insert(f.clone()); }
            }
            s.into_iter().collect()
        };

        let mut mem_seg_rows: Vec<crate::storage::segment_reader::SegmentRow> = mem_rows
            .iter()
            .map(|r| {
                let values = field_names
                    .iter()
                    .map(|f| r.fields.get(f).and_then(|v| v.to_f64()))
                    .collect();
                crate::storage::segment_reader::SegmentRow {
                    timestamp: r.timestamp,
                    values,
                }
            })
            .collect();

        seg_rows.append(&mut mem_seg_rows);
        seg_rows.sort_unstable_by_key(|r| r.timestamp);
        // Deduplicate by timestamp (MemTable wins over segment for same ts).
        seg_rows.dedup_by_key(|r| r.timestamp);

        Ok(seg_rows)
    }

    pub fn index(&self) -> &Arc<SegmentIndex> { &self.index }
    pub fn memtable(&self) -> &Arc<MemTable>  { &self.mem }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SeriesKey, Value, WriteEntry, ts};
    use tempfile::TempDir;

    fn entry(m: &str, timestamp: i64, val: f64) -> WriteEntry {
        WriteEntry::new(SeriesKey::new(m), timestamp).with_field("v", val)
    }

    #[test]
    fn write_and_scan_from_memtable() {
        let dir = TempDir::new().unwrap();
        let eng = Engine::open(EngineConfig::new(dir.path())).unwrap();
        let now = ts::now();

        eng.write(entry("cpu", now,       0.5)).unwrap();
        eng.write(entry("cpu", now + 1,   0.6)).unwrap();
        eng.write(entry("cpu", now + 2,   0.7)).unwrap();

        let rows = eng.scan(&SeriesKey::new("cpu"), now, now + 2).unwrap();
        assert_eq!(rows.len(), 2);
    }

    #[test]
    fn flush_and_scan_from_segments() {
        let dir = TempDir::new().unwrap();
        let eng = Engine::open(EngineConfig::new(dir.path())).unwrap();
        let now = ts::now();

        for i in 0..10i64 {
            eng.write(entry("temp", now + i, i as f64)).unwrap();
        }
        eng.flush().unwrap();

        // MemTable is empty after flush.
        assert!(eng.memtable().is_empty());

        let rows = eng.scan(&SeriesKey::new("temp"), now, now + 10).unwrap();
        assert_eq!(rows.len(), 10);
    }

    #[test]
    fn recovery_replays_wal() {
        let dir = TempDir::new().unwrap();
        let now = ts::now();

        {
            let eng = Engine::open(EngineConfig::new(dir.path())).unwrap();
            eng.write(entry("x", now,   1.0)).unwrap();
            eng.write(entry("x", now+1, 2.0)).unwrap();
            // Do NOT flush — data only in WAL + MemTable.
        }

        // Reopen — WAL replay should restore both points.
        let eng2 = Engine::open(EngineConfig::new(dir.path())).unwrap();
        let rows = eng2.scan(&SeriesKey::new("x"), now, now + 2).unwrap();
        assert_eq!(rows.len(), 2);
    }
}
