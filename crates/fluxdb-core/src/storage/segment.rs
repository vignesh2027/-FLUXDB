//! Segment file data structures and format constants.
//!
//! A segment is an immutable, compressed, on-disk file holding all the rows
//! for **one series** that were flushed from the MemTable at a point in time.
//!
//! ## Binary layout
//!
//! ```text
//! ┌─────────────────────────────────────────────────────┐
//! │ MAGIC        "FLUXDB01"  (8 bytes)                  │
//! │ VERSION      0x01        (1 byte)                   │
//! │ HEADER_LEN   u32 LE      (4 bytes)                  │
//! ├─────────────────────────────────────────────────────┤
//! │ Variable header (HEADER_LEN bytes)                  │
//! │   series_name   : u32_len + UTF-8 bytes             │
//! │   min_timestamp : i64 LE                            │
//! │   max_timestamp : i64 LE                            │
//! │   row_count     : u32 LE                            │
//! │   field_count   : u32 LE                            │
//! │   field_names[] : (u32_len + bytes) × field_count   │
//! ├─────────────────────────────────────────────────────┤
//! │ Timestamps block                                    │
//! │   block_len  : u32 LE                               │
//! │   block_data : compressed bytes (delta+zigzag)      │
//! ├─────────────────────────────────────────────────────┤
//! │ Value blocks  (one per field, same order as header) │
//! │   block_len  : u32 LE                               │
//! │   block_data : compressed bytes (gorilla/rle/raw)   │
//! ├─────────────────────────────────────────────────────┤
//! │ Sparse index                                        │
//! │   entry_count : u32 LE                              │
//! │   entries[]   : (i64 timestamp + u64 offset)        │
//! │                 one entry per SPARSE_INDEX_INTERVAL │
//! ├─────────────────────────────────────────────────────┤
//! │ Footer (fixed 24 bytes)                             │
//! │   sparse_index_offset : u64 LE                      │
//! │   data_start_offset   : u64 LE                      │
//! │   crc32               : u32 LE  (of all bytes before│
//! │                                  the footer crc32)  │
//! │   _padding            : u32 LE = 0                  │
//! └─────────────────────────────────────────────────────┘
//! ```

use std::path::{Path, PathBuf};
use serde::{Deserialize, Serialize};

use crate::error::{FluxError, FluxResult};
use crate::types::{SeriesKey, Timestamp, TimeRange};

// ── format constants ──────────────────────────────────────────────────────────

/// Magic bytes at the start of every segment file.
pub const SEGMENT_MAGIC: &[u8; 8] = b"FLUXDB01";

/// Current segment format version.
pub const SEGMENT_VERSION: u8 = 0x01;

/// One sparse-index entry every N rows.
pub const SPARSE_INDEX_INTERVAL: usize = 128;

/// Fixed size of the footer in bytes.
pub const FOOTER_SIZE: usize = 24;

// ── sparse index ──────────────────────────────────────────────────────────────

/// One entry in the sparse index: the timestamp of row `row_index` and
/// the **absolute byte offset** of the start of that row's timestamp in the
/// uncompressed timestamp sequence.
///
/// Because we store whole compressed blocks (not sub-blocks), the offset here
/// is the **row index** — used to binary-search for the first row in a range
/// after decompression.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SparseIndexEntry {
    pub timestamp: Timestamp,
    /// Row index within the decompressed column (0-based).
    pub row_index: u32,
}

// ── segment metadata ──────────────────────────────────────────────────────────

/// Everything the engine needs to know about a segment without reading the
/// full file — stored in memory and consulted during query planning.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SegmentMeta {
    /// Path to the `.seg` file on disk.
    pub path: PathBuf,
    /// The series this segment belongs to.
    pub series: SeriesKey,
    /// Earliest timestamp in this segment (inclusive).
    pub min_timestamp: Timestamp,
    /// Latest timestamp in this segment (inclusive).
    pub max_timestamp: Timestamp,
    /// Total number of (timestamp, row) pairs.
    pub row_count: u32,
    /// Field names stored in this segment (in block order).
    pub field_names: Vec<String>,
    /// Sparse index loaded from the file footer.
    pub sparse_index: Vec<SparseIndexEntry>,
    /// Size of the file on disk in bytes.
    pub file_size_bytes: u64,
}

impl SegmentMeta {
    /// Returns `true` if this segment's time range overlaps `range`.
    pub fn overlaps(&self, range: &TimeRange) -> bool {
        self.min_timestamp < range.end && self.max_timestamp >= range.start
    }

    /// Returns `true` if this segment contains any row in `[start, end)`.
    pub fn contains_range(&self, start: Timestamp, end: Timestamp) -> bool {
        self.min_timestamp < end && self.max_timestamp >= start
    }

    /// Use the sparse index to find the first row index that could contain
    /// `start`. Returns 0 if the index is empty or all entries are after start.
    pub fn seek_row(&self, start: Timestamp) -> u32 {
        if self.sparse_index.is_empty() {
            return 0;
        }
        // Find the last sparse index entry whose timestamp ≤ start.
        let pos = self.sparse_index
            .partition_point(|e| e.timestamp <= start);

        if pos == 0 {
            0
        } else {
            self.sparse_index[pos - 1].row_index
        }
    }

    /// Time range covered by this segment.
    pub fn time_range(&self) -> TimeRange {
        TimeRange::new(self.min_timestamp, self.max_timestamp + 1)
    }
}

// ── segment file reader (low-level header parsing) ────────────────────────────

/// Raw bytes read from a segment file, split into named sections.
/// Produced by `open_and_validate`; consumed by `SegmentReader`.
pub struct SegmentFile {
    pub meta: SegmentMeta,
    /// Absolute offset of the timestamps block (past the `block_len` u32).
    pub timestamps_block_offset: u64,
    /// Length of the compressed timestamps block.
    pub timestamps_block_len: u32,
    /// Per-field: (absolute offset of block data, compressed length).
    pub value_block_offsets: Vec<(u64, u32)>,
}

impl SegmentFile {
    /// Open, validate magic+version, parse header and footer, return metadata.
    pub fn open(path: impl AsRef<Path>) -> FluxResult<Self> {
        use std::io::{Read, Seek, SeekFrom};

        let path = path.as_ref();
        let mut f = std::fs::File::open(path)
            .map_err(|e| FluxError::io_path(path, e))?;

        let file_size = f.metadata()
            .map_err(|e| FluxError::io_path(path, e))?
            .len();

        // ── magic + version ───────────────────────────────────────────────────
        let mut magic = [0u8; 8];
        f.read_exact(&mut magic).map_err(|e| FluxError::io_path(path, e))?;
        if &magic != SEGMENT_MAGIC {
            return Err(FluxError::InvalidMagic { got: magic });
        }

        let mut version = [0u8; 1];
        f.read_exact(&mut version).map_err(|e| FluxError::io_path(path, e))?;
        if version[0] != SEGMENT_VERSION {
            return Err(FluxError::UnsupportedVersion { version: version[0] });
        }

        // ── footer (last 24 bytes) ────────────────────────────────────────────
        f.seek(SeekFrom::End(-(FOOTER_SIZE as i64)))
            .map_err(|e| FluxError::io_path(path, e))?;

        let mut footer = [0u8; FOOTER_SIZE];
        f.read_exact(&mut footer).map_err(|e| FluxError::io_path(path, e))?;

        let sparse_index_offset = u64::from_le_bytes(footer[0..8].try_into().unwrap());
        let data_start_offset   = u64::from_le_bytes(footer[8..16].try_into().unwrap());
        let stored_crc          = u32::from_le_bytes(footer[16..20].try_into().unwrap());

        // Validate CRC32 over everything before the crc32 field.
        let crc_end = file_size - FOOTER_SIZE as u64 + 16; // offset of crc32 field
        {
            use std::io::BufReader;
            let mut hasher = crc32fast::Hasher::new();
            f.seek(SeekFrom::Start(0))
                .map_err(|e| FluxError::io_path(path, e))?;
            let mut reader = BufReader::new(&mut f);
            let mut remaining = crc_end as usize;
            let mut buf = [0u8; 4096];
            while remaining > 0 {
                let to_read = remaining.min(buf.len());
                reader.read_exact(&mut buf[..to_read])
                    .map_err(|e| FluxError::io_path(path, e))?;
                hasher.update(&buf[..to_read]);
                remaining -= to_read;
            }
            let actual_crc = hasher.finalize();
            if actual_crc != stored_crc {
                return Err(FluxError::SegmentChecksum { block_index: 0 });
            }
        }

        // ── variable header ───────────────────────────────────────────────────
        f.seek(SeekFrom::Start(9)) // after magic (8) + version (1)
            .map_err(|e| FluxError::io_path(path, e))?;

        let header_len = read_u32_le(&mut f, path)? as usize;
        let mut header_buf = vec![0u8; header_len];
        f.read_exact(&mut header_buf).map_err(|e| FluxError::io_path(path, e))?;

        let (series_name, mut pos) = read_string_from(&header_buf, 0)?;
        let series = SeriesKey::parse(&series_name);

        let min_timestamp = i64::from_le_bytes(header_buf[pos..pos+8].try_into().unwrap());
        pos += 8;
        let max_timestamp = i64::from_le_bytes(header_buf[pos..pos+8].try_into().unwrap());
        pos += 8;
        let row_count = u32::from_le_bytes(header_buf[pos..pos+4].try_into().unwrap());
        pos += 4;
        let field_count = u32::from_le_bytes(header_buf[pos..pos+4].try_into().unwrap()) as usize;
        pos += 4;

        let mut field_names = Vec::with_capacity(field_count);
        for _ in 0..field_count {
            let (name, consumed) = read_string_from(&header_buf, pos)?;
            pos += consumed;
            field_names.push(name);
        }

        // ── data block offsets ────────────────────────────────────────────────
        // data_start_offset points to the `block_len` u32 of the timestamps block.
        let mut cur_offset = data_start_offset;
        f.seek(SeekFrom::Start(cur_offset))
            .map_err(|e| FluxError::io_path(path, e))?;

        let ts_block_len = read_u32_le(&mut f, path)?;
        let timestamps_block_offset = cur_offset + 4;
        cur_offset += 4 + ts_block_len as u64;

        let mut value_block_offsets = Vec::with_capacity(field_count);
        for _ in 0..field_count {
            f.seek(SeekFrom::Start(cur_offset))
                .map_err(|e| FluxError::io_path(path, e))?;
            let vblock_len = read_u32_le(&mut f, path)?;
            value_block_offsets.push((cur_offset + 4, vblock_len));
            cur_offset += 4 + vblock_len as u64;
        }

        // ── sparse index ──────────────────────────────────────────────────────
        f.seek(SeekFrom::Start(sparse_index_offset))
            .map_err(|e| FluxError::io_path(path, e))?;

        let entry_count = read_u32_le(&mut f, path)? as usize;
        let mut sparse_index = Vec::with_capacity(entry_count);
        for _ in 0..entry_count {
            let mut entry_buf = [0u8; 12];
            f.read_exact(&mut entry_buf)
                .map_err(|e| FluxError::io_path(path, e))?;
            let ts       = i64::from_le_bytes(entry_buf[0..8].try_into().unwrap());
            let row_idx  = u32::from_le_bytes(entry_buf[8..12].try_into().unwrap());
            sparse_index.push(SparseIndexEntry { timestamp: ts, row_index: row_idx });
        }

        let meta = SegmentMeta {
            path: path.to_path_buf(),
            series,
            min_timestamp,
            max_timestamp,
            row_count,
            field_names,
            sparse_index,
            file_size_bytes: file_size,
        };

        Ok(Self {
            meta,
            timestamps_block_offset,
            timestamps_block_len: ts_block_len,
            value_block_offsets,
        })
    }
}

// ── helpers ───────────────────────────────────────────────────────────────────

/// Read a length-prefixed UTF-8 string from `buf[pos..]`.
/// Returns `(string, bytes_consumed)`.
pub(crate) fn read_string_from(buf: &[u8], pos: usize) -> FluxResult<(String, usize)> {
    if pos + 4 > buf.len() {
        return Err(FluxError::Compression(
            format!("string length field truncated at offset {pos}")
        ));
    }
    let len = u32::from_le_bytes(buf[pos..pos+4].try_into().unwrap()) as usize;
    if pos + 4 + len > buf.len() {
        return Err(FluxError::Compression(
            format!("string body truncated at offset {}", pos + 4)
        ));
    }
    let s = std::str::from_utf8(&buf[pos+4..pos+4+len])
        .map_err(|e| FluxError::Deserialize(e.to_string()))?
        .to_owned();
    Ok((s, 4 + len))
}

/// Read a little-endian u32 from a `Read` source.
pub(crate) fn read_u32_le(r: &mut impl std::io::Read, path: &Path) -> FluxResult<u32> {
    let mut buf = [0u8; 4];
    r.read_exact(&mut buf).map_err(|e| FluxError::io_path(path, e))?;
    Ok(u32::from_le_bytes(buf))
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::TimeRange;

    fn meta(min: Timestamp, max: Timestamp) -> SegmentMeta {
        SegmentMeta {
            path: PathBuf::from("/tmp/test.seg"),
            series: SeriesKey::new("cpu"),
            min_timestamp: min,
            max_timestamp: max,
            row_count: 10,
            field_names: vec!["value".into()],
            sparse_index: vec![
                SparseIndexEntry { timestamp: 100, row_index: 0 },
                SparseIndexEntry { timestamp: 228, row_index: 128 },
                SparseIndexEntry { timestamp: 356, row_index: 256 },
            ],
            file_size_bytes: 1024,
        }
    }

    #[test]
    fn overlaps_logic() {
        let m = meta(100, 500);
        assert!( m.overlaps(&TimeRange::new(200, 300)));
        assert!( m.overlaps(&TimeRange::new(50,  150)));
        assert!( m.overlaps(&TimeRange::new(450, 600)));
        assert!(!m.overlaps(&TimeRange::new(501, 700)));
        assert!(!m.overlaps(&TimeRange::new(0,   100)));
    }

    #[test]
    fn seek_row_binary_search() {
        let m = meta(100, 500);
        // Before first index entry
        assert_eq!(m.seek_row(50),  0);
        // Exactly at first entry
        assert_eq!(m.seek_row(100), 0);
        // Between first and second
        assert_eq!(m.seek_row(200), 0);
        // At second entry
        assert_eq!(m.seek_row(228), 128);
        // Between second and third
        assert_eq!(m.seek_row(300), 128);
        // At third entry
        assert_eq!(m.seek_row(356), 256);
        // After all entries
        assert_eq!(m.seek_row(400), 256);
    }

    #[test]
    fn seek_row_empty_index() {
        let mut m = meta(0, 1000);
        m.sparse_index.clear();
        assert_eq!(m.seek_row(500), 0);
    }
}
