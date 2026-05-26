//! Segment file writer.
//!
//! Converts a `SeriesDump` (rows drained from a MemTable) into an immutable,
//! compressed `.seg` file on disk.
//!
//! Writing is a single sequential pass:
//!   1. Header (series name, time range, field list)
//!   2. Compressed timestamp block
//!   3. Compressed value blocks (one per field)
//!   4. Sparse index
//!   5. Footer (offsets + CRC32)

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use crate::compression::codec;
use crate::error::{FluxError, FluxResult};
use crate::storage::memtable::SeriesDump;
use crate::storage::segment::{
    SegmentMeta, SparseIndexEntry,
    FOOTER_SIZE, SEGMENT_MAGIC, SEGMENT_VERSION, SPARSE_INDEX_INTERVAL,
};
use crate::types::Timestamp;

// ── writer ────────────────────────────────────────────────────────────────────

/// Writes a single segment file from a `SeriesDump`.
pub struct SegmentWriter {
    /// Where the completed file will live.
    path: PathBuf,
}

impl SegmentWriter {
    pub fn new(path: impl AsRef<Path>) -> Self {
        Self { path: path.as_ref().to_path_buf() }
    }

    /// Encode and write `dump` to disk, return the metadata for this segment.
    pub fn write(&self, dump: &SeriesDump) -> FluxResult<SegmentMeta> {
        if dump.rows.is_empty() {
            return Err(FluxError::Other("cannot write empty SeriesDump".into()));
        }

        // ── collect columns ───────────────────────────────────────────────────
        // Gather the union of all field names present across rows, sorted for
        // deterministic block order.
        let field_names: Vec<String> = {
            let mut names: std::collections::BTreeSet<String> = Default::default();
            for row in &dump.rows {
                for k in row.fields.keys() {
                    names.insert(k.clone());
                }
            }
            names.into_iter().collect()
        };

        let row_count = dump.rows.len();
        let series_name = dump.series.to_string_key();

        let min_ts = dump.rows.first().unwrap().timestamp;
        let max_ts = dump.rows.last().unwrap().timestamp;

        // Build column vectors (NaN-fill missing fields).
        let timestamps: Vec<Timestamp> = dump.rows.iter().map(|r| r.timestamp).collect();
        let value_columns: Vec<Vec<f64>> = field_names
            .iter()
            .map(|field| {
                dump.rows
                    .iter()
                    .map(|row| {
                        row.fields
                            .get(field)
                            .and_then(|v| v.to_f64())
                            .unwrap_or(f64::NAN)
                    })
                    .collect()
            })
            .collect();

        // ── compress blocks ───────────────────────────────────────────────────
        let ts_block    = codec::compress_timestamps(&timestamps)?;
        let val_blocks: Vec<Vec<u8>> = value_columns
            .iter()
            .map(|col| codec::compress_values(col))
            .collect::<FluxResult<_>>()?;

        // ── build sparse index ────────────────────────────────────────────────
        let sparse_index: Vec<SparseIndexEntry> = timestamps
            .iter()
            .enumerate()
            .filter(|(i, _)| i % SPARSE_INDEX_INTERVAL == 0)
            .map(|(i, &ts)| SparseIndexEntry {
                timestamp: ts,
                row_index: i as u32,
            })
            .collect();

        // ── encode variable header ────────────────────────────────────────────
        let header_bytes = encode_header(&series_name, min_ts, max_ts, row_count, &field_names);

        // ── write file ────────────────────────────────────────────────────────
        let tmp_path = self.path.with_extension("seg.tmp");
        {
            let file = std::fs::OpenOptions::new()
                .create(true)
                .write(true)
                .truncate(true)
                .open(&tmp_path)
                .map_err(|e| FluxError::io_path(&tmp_path, e))?;

            let mut w = BufWriter::new(file);
            let mut hasher = crc32fast::Hasher::new();

            macro_rules! write_bytes {
                ($bytes:expr) => {{
                    let b: &[u8] = $bytes;
                    w.write_all(b).map_err(|e| FluxError::io_path(&tmp_path, e))?;
                    hasher.update(b);
                }};
            }

            // Magic + version + header_len + header
            write_bytes!(SEGMENT_MAGIC);
            write_bytes!(&[SEGMENT_VERSION]);
            write_bytes!(&(header_bytes.len() as u32).to_le_bytes());
            write_bytes!(&header_bytes);

            // Record where data blocks start (after magic+version+header_len+header).
            let data_start_offset: u64 = (8 + 1 + 4 + header_bytes.len()) as u64;

            // Timestamps block: [len: u32][data]
            write_bytes!(&(ts_block.len() as u32).to_le_bytes());
            write_bytes!(&ts_block);

            // Value blocks: [len: u32][data] for each field
            for vblock in &val_blocks {
                write_bytes!(&(vblock.len() as u32).to_le_bytes());
                write_bytes!(vblock);
            }

            // Sparse index: [entry_count: u32][(ts: i64)(row_idx: u32)]…
            let sparse_index_offset: u64 = {
                // = data_start_offset + 4 + ts_block.len()
                //   + sum(4 + vblock.len() for each vblock)
                let mut off = data_start_offset;
                off += 4 + ts_block.len() as u64;
                for vb in &val_blocks {
                    off += 4 + vb.len() as u64;
                }
                off
            };

            write_bytes!(&(sparse_index.len() as u32).to_le_bytes());
            for entry in &sparse_index {
                write_bytes!(&entry.timestamp.to_le_bytes());
                write_bytes!(&entry.row_index.to_le_bytes());
            }

            // Footer: [sparse_index_offset: u64][data_start_offset: u64][crc32: u32][pad: u32]
            // The CRC covers everything up to (but not including) the crc32 field itself,
            // so we hash the two offset fields before finalising.
            write_bytes!(&sparse_index_offset.to_le_bytes());
            write_bytes!(&data_start_offset.to_le_bytes());
            let crc = hasher.finalize();
            w.write_all(&crc.to_le_bytes())
                .map_err(|e| FluxError::io_path(&tmp_path, e))?;
            w.write_all(&0u32.to_le_bytes())
                .map_err(|e| FluxError::io_path(&tmp_path, e))?;

            w.flush().map_err(|e| FluxError::io_path(&tmp_path, e))?;
            w.into_inner()
                .map_err(|e| FluxError::io_path(&tmp_path, e.into_error()))?
                .sync_all()
                .map_err(|e| FluxError::io_path(&tmp_path, e))?;
        }

        // Atomic rename: only visible to readers once complete.
        std::fs::rename(&tmp_path, &self.path)
            .map_err(|e| FluxError::io_path(&self.path, e))?;

        let file_size = std::fs::metadata(&self.path)
            .map_err(|e| FluxError::io_path(&self.path, e))?
            .len();

        let _ = FOOTER_SIZE; // silence dead-code warning

        Ok(SegmentMeta {
            path: self.path.clone(),
            series: dump.series.clone(),
            min_timestamp: min_ts,
            max_timestamp: max_ts,
            row_count: row_count as u32,
            field_names,
            sparse_index,
            file_size_bytes: file_size,
        })
    }
}

// ── helpers ───────────────────────────────────────────────────────────────────

/// Encode the variable-width header section into a byte buffer.
fn encode_header(
    series_name: &str,
    min_ts: Timestamp,
    max_ts: Timestamp,
    row_count: usize,
    field_names: &[String],
) -> Vec<u8> {
    let mut buf = Vec::new();
    write_string(&mut buf, series_name);
    buf.extend_from_slice(&min_ts.to_le_bytes());
    buf.extend_from_slice(&max_ts.to_le_bytes());
    buf.extend_from_slice(&(row_count as u32).to_le_bytes());
    buf.extend_from_slice(&(field_names.len() as u32).to_le_bytes());
    for name in field_names {
        write_string(&mut buf, name);
    }
    buf
}

/// Write a length-prefixed UTF-8 string into `buf`.
fn write_string(buf: &mut Vec<u8>, s: &str) {
    buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
    buf.extend_from_slice(s.as_bytes());
}

// ── segment naming ────────────────────────────────────────────────────────────

/// Generate a segment file name from a series key and a monotonic sequence number.
///
/// Format: `<seq:08>-<sanitised_series>.seg`
/// e.g. `00000001-cpu_host_web1.seg`
pub fn segment_path(dir: &Path, seq: u64, series: &str) -> PathBuf {
    // Replace characters that are unsafe on most filesystems.
    let safe: String = series
        .chars()
        .map(|c| if c.is_alphanumeric() || c == '-' || c == '_' { c } else { '_' })
        .collect();
    dir.join(format!("{seq:08}-{safe}.seg"))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::memtable::{MemRow, SeriesDump};
    use crate::storage::segment::SegmentFile;
    use crate::types::{SeriesKey, Value, ts};
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    fn make_dump(measurement: &str, n: usize) -> SeriesDump {
        let base = ts::now();
        let rows = (0..n)
            .map(|i| {
                let mut fields = BTreeMap::new();
                fields.insert("usage".to_owned(), Value::Float(0.5 + i as f64 * 0.001));
                fields.insert("idle".to_owned(),  Value::Float(0.5 - i as f64 * 0.001));
                MemRow { timestamp: base + i as i64 * 1_000_000, fields }
            })
            .collect();
        SeriesDump {
            series: SeriesKey::new(measurement),
            rows,
        }
    }

    #[test]
    fn write_and_open_segment() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("00000001-cpu.seg");

        let dump = make_dump("cpu", 500);
        let meta = SegmentWriter::new(&path).write(&dump).unwrap();

        assert_eq!(meta.row_count, 500);
        assert_eq!(meta.field_names, vec!["idle", "usage"]); // BTreeSet sorts them
        assert_eq!(meta.series.measurement, "cpu");
        assert!(meta.file_size_bytes > 100);

        // Re-open and validate via SegmentFile
        let sf = SegmentFile::open(&path).unwrap();
        assert_eq!(sf.meta.row_count, 500);
        assert_eq!(sf.meta.min_timestamp, dump.rows[0].timestamp);
        assert_eq!(sf.meta.max_timestamp, dump.rows[499].timestamp);
        assert_eq!(sf.meta.field_names, vec!["idle", "usage"]);
    }

    #[test]
    fn sparse_index_entries_correct() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("idx.seg");
        let dump = make_dump("temp", 300);

        let meta = SegmentWriter::new(&path).write(&dump).unwrap();

        // 300 rows / 128 = entries at rows 0, 128, 256
        assert_eq!(meta.sparse_index.len(), 3);
        assert_eq!(meta.sparse_index[0].row_index, 0);
        assert_eq!(meta.sparse_index[1].row_index, 128);
        assert_eq!(meta.sparse_index[2].row_index, 256);
    }

    #[test]
    fn round_trip_timestamps() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("ts.seg");
        let dump = make_dump("net", 1000);

        let meta = SegmentWriter::new(&path).write(&dump).unwrap();
        assert_eq!(meta.min_timestamp, dump.rows.first().unwrap().timestamp);
        assert_eq!(meta.max_timestamp, dump.rows.last().unwrap().timestamp);
    }

    #[test]
    fn crc_mismatch_detected() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("corrupt.seg");
        let dump = make_dump("x", 50);
        SegmentWriter::new(&path).write(&dump).unwrap();

        // Flip a byte in the middle of the file.
        let mut data = std::fs::read(&path).unwrap();
        let mid = data.len() / 2;
        data[mid] ^= 0xFF;
        std::fs::write(&path, &data).unwrap();

        let result = SegmentFile::open(&path);
        assert!(matches!(result, Err(FluxError::SegmentChecksum { .. })));
    }

    #[test]
    fn empty_dump_rejected() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("empty.seg");
        let dump = SeriesDump { series: SeriesKey::new("x"), rows: vec![] };
        assert!(SegmentWriter::new(&path).write(&dump).is_err());
    }

    #[test]
    fn segment_path_sanitises_series_name() {
        let dir = std::path::Path::new("/tmp");
        let p = segment_path(dir, 7, "cpu,host=web1,region=us-east");
        let fname = p.file_name().unwrap().to_string_lossy();
        assert!(fname.starts_with("00000007-"));
        assert!(!fname.contains(','));
        assert!(!fname.contains('='));
    }
}
