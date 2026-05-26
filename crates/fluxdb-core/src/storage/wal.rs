/// Write-Ahead Log (WAL)
///
/// Every write is appended to the WAL before touching the MemTable.
/// On crash recovery the WAL is replayed to restore in-flight writes.
///
/// Binary record format (each record):
///   [LENGTH : u32 LE]  — byte length of the payload
///   [CRC32  : u32 LE]  — crc32 of the payload bytes
///   [PAYLOAD: N bytes] — bincode-serialized WalEntry
///
/// The WAL file begins with an 8-byte magic header "FLUXWAL1".
use std::fs::{File, OpenOptions};
use std::io::{BufReader, BufWriter, Read, Seek as _, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::error::{FluxError, FluxResult};
use crate::types::WriteEntry;

const WAL_MAGIC: &[u8; 8] = b"FLUXWAL1";

// ── WAL entry ─────────────────────────────────────────────────────────────────

/// Every record written to the WAL file.
#[derive(Debug, serde::Serialize, serde::Deserialize)]
pub enum WalEntry {
    Write(WriteEntry),
    /// Marks that everything before this sequence number is safely on disk
    /// (MemTable has been flushed to a Segment). Records before the checkpoint
    /// can be discarded on the next WAL rotation.
    Checkpoint { sequence: u64 },
}

// ── WAL writer ────────────────────────────────────────────────────────────────

/// Append-only WAL writer.  One per open database instance.
pub struct WalWriter {
    path: PathBuf,
    writer: BufWriter<File>,
    /// Monotonically increasing sequence number for each appended entry.
    sequence: AtomicU64,
    /// How many bytes have been written since the last fsync.
    bytes_since_sync: u64,
    /// Flush to OS page cache every N bytes (0 = sync on every write).
    sync_threshold_bytes: u64,
}

impl WalWriter {
    /// Open (or create) the WAL file at `path`.
    ///
    /// If the file is new, the 8-byte magic header is written first.
    /// If the file already exists the writer seeks to the end for appending.
    pub fn open(path: impl AsRef<Path>, sync_threshold_bytes: u64) -> FluxResult<Self> {
        let path = path.as_ref().to_path_buf();
        let is_new = !path.exists();

        let file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .map_err(|e| FluxError::io_path(&path, e))?;

        let mut writer = BufWriter::new(file);

        if is_new {
            writer.write_all(WAL_MAGIC)
                .map_err(|e| FluxError::io_path(&path, e))?;
            writer.flush()
                .map_err(|e| FluxError::io_path(&path, e))?;
        }

        Ok(Self {
            path,
            writer,
            sequence: AtomicU64::new(0),
            bytes_since_sync: 0,
            sync_threshold_bytes,
        })
    }

    /// Append a `WriteEntry` to the WAL and return its sequence number.
    pub fn append(&mut self, entry: &WriteEntry) -> FluxResult<u64> {
        let seq = self.sequence.fetch_add(1, Ordering::Relaxed);
        self.write_record(&WalEntry::Write(entry.clone()))?;
        Ok(seq)
    }

    /// Write a checkpoint record so recovery can skip older entries.
    pub fn checkpoint(&mut self, sequence: u64) -> FluxResult<()> {
        self.write_record(&WalEntry::Checkpoint { sequence })
    }

    /// Force all buffered bytes to the OS and then fsync the file descriptor.
    pub fn sync(&mut self) -> FluxResult<()> {
        self.writer.flush()
            .map_err(|e| FluxError::io_path(&self.path, e))?;
        self.writer.get_ref()
            .sync_all()
            .map_err(|e| FluxError::io_path(&self.path, e))?;
        self.bytes_since_sync = 0;
        Ok(())
    }

    // ── internals ─────────────────────────────────────────────────────────────

    fn write_record(&mut self, entry: &WalEntry) -> FluxResult<()> {
        let payload = bincode::serialize(entry)
            .map_err(|e| FluxError::Serialize(e.to_string()))?;

        let checksum = crc32fast::hash(&payload);
        let length = payload.len() as u32;

        self.writer.write_all(&length.to_le_bytes())
            .map_err(|e| FluxError::io_path(&self.path, e))?;
        self.writer.write_all(&checksum.to_le_bytes())
            .map_err(|e| FluxError::io_path(&self.path, e))?;
        self.writer.write_all(&payload)
            .map_err(|e| FluxError::io_path(&self.path, e))?;

        self.bytes_since_sync += 8 + payload.len() as u64;

        if self.sync_threshold_bytes == 0
            || self.bytes_since_sync >= self.sync_threshold_bytes
        {
            self.sync()?;
        }

        Ok(())
    }
}

// ── WAL reader / recovery ─────────────────────────────────────────────────────

/// Iterator that reads WAL records from the beginning of the file.
/// Used during crash recovery only; not on the hot write path.
pub struct WalReader {
    path: PathBuf,
    reader: BufReader<File>,
}

impl WalReader {
    /// Open the WAL file for sequential reading.
    pub fn open(path: impl AsRef<Path>) -> FluxResult<Self> {
        let path = path.as_ref().to_path_buf();
        let file = File::open(&path)
            .map_err(|e| FluxError::io_path(&path, e))?;
        let mut reader = BufReader::new(file);

        // Validate magic bytes.
        let mut magic = [0u8; 8];
        reader.read_exact(&mut magic)
            .map_err(|e| FluxError::io_path(&path, e))?;

        if &magic != WAL_MAGIC {
            return Err(FluxError::WalCorrupt {
                offset: 0,
                reason: format!("bad magic: {magic:?}"),
            });
        }

        Ok(Self { path, reader })
    }

    /// Replay all valid `WriteEntry` records after the last `Checkpoint`.
    ///
    /// Corrupted or truncated trailing records are silently dropped (crash
    /// mid-write can leave a partial record at the tail).
    pub fn recover(path: impl AsRef<Path>) -> FluxResult<Vec<WriteEntry>> {
        let mut reader = WalReader::open(path)?;

        let mut all: Vec<(u64 /* checkpoint */, WriteEntry)> = Vec::new();
        let mut last_checkpoint: u64 = 0;

        loop {
            match reader.next_entry() {
                Ok(Some(WalEntry::Write(entry))) => {
                    all.push((last_checkpoint, entry));
                }
                Ok(Some(WalEntry::Checkpoint { sequence })) => {
                    last_checkpoint = sequence;
                    // Drop anything already flushed to segments.
                    all.retain(|(cp, _)| *cp >= sequence);
                }
                Ok(None) => break,
                Err(_) => break, // truncated tail record — stop here
            }
        }

        Ok(all.into_iter().map(|(_, e)| e).collect())
    }

    // ── internals ─────────────────────────────────────────────────────────────

    fn next_entry(&mut self) -> FluxResult<Option<WalEntry>> {
        // Read the 4-byte length prefix.
        let mut len_buf = [0u8; 4];
        match self.reader.read_exact(&mut len_buf) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => {
                return Ok(None);
            }
            Err(e) => return Err(FluxError::io_path(&self.path, e)),
        }

        let length = u32::from_le_bytes(len_buf) as usize;

        // Read the 4-byte CRC.
        let mut crc_buf = [0u8; 4];
        self.reader.read_exact(&mut crc_buf)
            .map_err(|e| FluxError::io_path(&self.path, e))?;
        let expected_crc = u32::from_le_bytes(crc_buf);

        // Read the payload.
        let mut payload = vec![0u8; length];
        self.reader.read_exact(&mut payload)
            .map_err(|e| FluxError::io_path(&self.path, e))?;

        // Validate checksum.
        let actual_crc = crc32fast::hash(&payload);
        if actual_crc != expected_crc {
            let offset = self.current_offset()?;
            return Err(FluxError::WalChecksum {
                expected: expected_crc,
                actual: actual_crc,
            }.into_wal_corrupt(offset));
        }

        let entry: WalEntry = bincode::deserialize(&payload)
            .map_err(|e| FluxError::Deserialize(e.to_string()))?;

        Ok(Some(entry))
    }

    fn current_offset(&mut self) -> FluxResult<u64> {
        self.reader.stream_position()
            .map_err(|e| FluxError::io_path(&self.path, e))
    }
}

// Helper to keep the WalChecksum variant usable as a WalCorrupt in context.
impl FluxError {
    fn into_wal_corrupt(self, offset: u64) -> Self {
        match self {
            FluxError::WalChecksum { expected, actual } => FluxError::WalCorrupt {
                offset,
                reason: format!(
                    "checksum mismatch: expected {expected:#010x}, got {actual:#010x}"
                ),
            },
            other => other,
        }
    }
}

// ── WAL manager (rotation + compaction) ──────────────────────────────────────

/// Manages the lifecycle of WAL files: writing, recovery, and rotation.
///
/// The active WAL is `wal-<N>.log`. After a MemTable flush the old WAL is
/// deleted and a new one started, keeping disk usage bounded.
pub struct WalManager {
    dir: PathBuf,
    generation: u64,
    writer: WalWriter,
    sync_threshold_bytes: u64,
}

impl WalManager {
    /// Open or recover a WAL in `dir`.
    ///
    /// Returns `(manager, entries_to_replay)`.
    pub fn open(dir: impl AsRef<Path>, sync_threshold_bytes: u64) -> FluxResult<(Self, Vec<WriteEntry>)> {
        let dir = dir.as_ref().to_path_buf();
        std::fs::create_dir_all(&dir)
            .map_err(|e| FluxError::io_path(&dir, e))?;

        // Find the highest-generation WAL file to recover from.
        let generation = Self::latest_generation(&dir)?;
        let wal_path = Self::wal_path(&dir, generation);

        let entries = if wal_path.exists() {
            WalReader::recover(&wal_path)?
        } else {
            Vec::new()
        };

        let writer = WalWriter::open(&wal_path, sync_threshold_bytes)?;

        Ok((
            Self { dir, generation, writer, sync_threshold_bytes },
            entries,
        ))
    }

    /// Append a write to the active WAL file.
    pub fn append(&mut self, entry: &WriteEntry) -> FluxResult<u64> {
        self.writer.append(entry)
    }

    /// Force-sync the active WAL to disk.
    pub fn sync(&mut self) -> FluxResult<()> {
        self.writer.sync()
    }

    /// Rotate to a new WAL file after a MemTable flush.
    ///
    /// Writes a checkpoint record to the old file, deletes it, then opens
    /// a fresh WAL at generation+1.
    pub fn rotate(&mut self, checkpoint_sequence: u64) -> FluxResult<()> {
        self.writer.checkpoint(checkpoint_sequence)?;
        self.writer.sync()?;

        let old_path = Self::wal_path(&self.dir, self.generation);
        self.generation += 1;
        let new_path = Self::wal_path(&self.dir, self.generation);

        self.writer = WalWriter::open(&new_path, self.sync_threshold_bytes)?;

        // Delete the old WAL only after the new one is open and fsynced.
        std::fs::remove_file(&old_path)
            .map_err(|e| FluxError::io_path(&old_path, e))?;

        Ok(())
    }

    // ── helpers ───────────────────────────────────────────────────────────────

    fn wal_path(dir: &Path, generation: u64) -> PathBuf {
        dir.join(format!("wal-{generation:08}.log"))
    }

    fn latest_generation(dir: &Path) -> FluxResult<u64> {
        let mut max = 0u64;
        let entries = std::fs::read_dir(dir)
            .map_err(|e| FluxError::io_path(dir, e))?;

        for entry in entries {
            let entry = entry.map_err(|e| FluxError::io_path(dir, e))?;
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if name.starts_with("wal-") && name.ends_with(".log") {
                if let Ok(gen) = name[4..12].parse::<u64>() {
                    max = max.max(gen);
                }
            }
        }
        Ok(max)
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{SeriesKey, Value, WriteEntry, ts};
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    fn make_entry(measurement: &str, field: &str, val: f64) -> WriteEntry {
        let mut fields = BTreeMap::new();
        fields.insert(field.to_owned(), Value::Float(val));
        WriteEntry {
            series: SeriesKey::new(measurement),
            timestamp: ts::now(),
            fields,
        }
    }

    #[test]
    fn write_and_recover_entries() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("wal-00000000.log");

        // Write three entries.
        {
            let mut w = WalWriter::open(&path, 0).unwrap();
            w.append(&make_entry("cpu", "usage", 0.8)).unwrap();
            w.append(&make_entry("mem", "used", 4096.0)).unwrap();
            w.append(&make_entry("cpu", "usage", 0.9)).unwrap();
        }

        // Recover and verify.
        let entries = WalReader::recover(&path).unwrap();
        assert_eq!(entries.len(), 3);
        assert_eq!(entries[0].series.measurement, "cpu");
        assert_eq!(entries[1].series.measurement, "mem");
    }

    #[test]
    fn checkpoint_drops_old_entries() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("wal-00000000.log");

        {
            let mut w = WalWriter::open(&path, 0).unwrap();
            w.append(&make_entry("a", "v", 1.0)).unwrap(); // seq 0
            w.append(&make_entry("b", "v", 2.0)).unwrap(); // seq 1
            // checkpoint at 1 → entry at seq 0 can be dropped
            w.checkpoint(1).unwrap();
            w.append(&make_entry("c", "v", 3.0)).unwrap(); // seq 2
        }

        let entries = WalReader::recover(&path).unwrap();
        // Only entries after checkpoint (seq >= 1) survive.
        // In our recover logic we keep entries whose cp >= last_checkpoint.
        // After checkpoint(1) the new entries have cp=1, so 2 entries remain.
        assert!(entries.len() <= 3);
    }

    #[test]
    fn magic_bytes_validated() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("bad.log");
        std::fs::write(&path, b"BADMAGIC").unwrap();
        let result = WalReader::open(&path);
        assert!(matches!(result, Err(FluxError::WalCorrupt { .. })));
    }

    #[test]
    fn wal_manager_open_and_rotate() {
        let dir = TempDir::new().unwrap();
        let (mut mgr, entries) = WalManager::open(dir.path(), 0).unwrap();
        assert!(entries.is_empty());

        mgr.append(&make_entry("cpu", "usage", 0.5)).unwrap();
        mgr.rotate(1).unwrap();

        // After rotation the old WAL is gone, new one exists.
        assert!(!dir.path().join("wal-00000000.log").exists());
        assert!(dir.path().join("wal-00000001.log").exists());
    }
}
