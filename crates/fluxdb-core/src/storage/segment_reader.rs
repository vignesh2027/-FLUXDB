//! Segment file reader — decompresses blocks and returns rows for a time range.

use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use crate::compression::codec;
use crate::error::{FluxError, FluxResult};
use crate::storage::segment::SegmentFile;
use crate::types::{Timestamp, Value};

/// A decoded row from a segment scan.
#[derive(Debug, Clone)]
pub struct SegmentRow {
    pub timestamp: Timestamp,
    /// Parallel to `SegmentMeta::field_names`.
    pub values: Vec<Option<f64>>,
}

/// Reads and decompresses a segment, filtering to `[start, end)`.
pub struct SegmentReader {
    seg: SegmentFile,
}

impl SegmentReader {
    pub fn open(path: impl AsRef<Path>) -> FluxResult<Self> {
        Ok(Self { seg: SegmentFile::open(path)? })
    }

    /// Scan all rows in `[start, end)`, returning them sorted ascending.
    pub fn scan(&self, start: Timestamp, end: Timestamp) -> FluxResult<Vec<SegmentRow>> {
        if !self.seg.meta.contains_range(start, end) {
            return Ok(Vec::new());
        }

        // Determine the starting row via the sparse index.
        let first_row = self.seg.meta.seek_row(start) as usize;

        // Read + decompress timestamps.
        let timestamps = self.read_timestamps()?;

        // Read + decompress all value columns.
        let value_cols = self.read_value_columns()?;

        // Filter rows that fall within [start, end).
        let rows = timestamps
            .iter()
            .enumerate()
            .skip(first_row)
            .filter(|(_, &ts)| ts >= start && ts < end)
            .map(|(i, &ts)| SegmentRow {
                timestamp: ts,
                values: value_cols.iter().map(|col| col.get(i).copied()).collect(),
            })
            .collect();

        Ok(rows)
    }

    /// Read every row, no time filter.
    pub fn scan_all(&self) -> FluxResult<Vec<SegmentRow>> {
        self.scan(i64::MIN, i64::MAX)
    }

    /// Decompress only the timestamp column.
    pub fn read_timestamps(&self) -> FluxResult<Vec<Timestamp>> {
        let path = &self.seg.meta.path;
        let mut f = std::fs::File::open(path)
            .map_err(|e| FluxError::io_path(path, e))?;

        f.seek(SeekFrom::Start(self.seg.timestamps_block_offset))
            .map_err(|e| FluxError::io_path(path, e))?;

        let mut buf = vec![0u8; self.seg.timestamps_block_len as usize];
        f.read_exact(&mut buf)
            .map_err(|e| FluxError::io_path(path, e))?;

        codec::decompress_timestamps(&buf)
    }

    /// Decompress all value columns, returning `Vec<Vec<f64>>` (outer = field index).
    pub fn read_value_columns(&self) -> FluxResult<Vec<Vec<f64>>> {
        let path = &self.seg.meta.path;
        let mut f = std::fs::File::open(path)
            .map_err(|e| FluxError::io_path(path, e))?;

        self.seg
            .value_block_offsets
            .iter()
            .map(|&(offset, len)| {
                f.seek(SeekFrom::Start(offset))
                    .map_err(|e| FluxError::io_path(path, e))?;
                let mut buf = vec![0u8; len as usize];
                f.read_exact(&mut buf)
                    .map_err(|e| FluxError::io_path(path, e))?;
                codec::decompress_values(&buf)
            })
            .collect()
    }

    pub fn meta(&self) -> &crate::storage::segment::SegmentMeta {
        &self.seg.meta
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::memtable::{MemRow, SeriesDump};
    use crate::storage::segment_writer::SegmentWriter;
    use crate::types::{SeriesKey, Value, ts};
    use std::collections::BTreeMap;
    use tempfile::TempDir;

    fn make_dump(n: usize) -> SeriesDump {
        let base = 1_700_000_000_000_000_000i64;
        let rows = (0..n)
            .map(|i| {
                let mut fields = BTreeMap::new();
                fields.insert("v".to_owned(), Value::Float(i as f64));
                MemRow { timestamp: base + i as i64 * 1_000_000_000, fields }
            })
            .collect();
        SeriesDump { series: SeriesKey::new("cpu"), rows }
    }

    #[test]
    fn full_scan_returns_all_rows() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("test.seg");
        let dump = make_dump(200);
        SegmentWriter::new(&path).write(&dump).unwrap();

        let reader = SegmentReader::open(&path).unwrap();
        let rows = reader.scan_all().unwrap();
        assert_eq!(rows.len(), 200);
        assert_eq!(rows[0].timestamp, dump.rows[0].timestamp);
        assert_eq!(rows[199].timestamp, dump.rows[199].timestamp);
    }

    #[test]
    fn range_scan_filters_correctly() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("range.seg");
        let dump = make_dump(100);
        SegmentWriter::new(&path).write(&dump).unwrap();

        let start = dump.rows[20].timestamp;
        let end   = dump.rows[50].timestamp;
        let reader = SegmentReader::open(&path).unwrap();
        let rows = reader.scan(start, end).unwrap();
        assert_eq!(rows.len(), 30); // [20, 50)
        assert_eq!(rows[0].timestamp,  start);
        assert_eq!(rows[29].timestamp, dump.rows[49].timestamp);
    }

    #[test]
    fn out_of_range_returns_empty() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("oor.seg");
        let dump = make_dump(50);
        SegmentWriter::new(&path).write(&dump).unwrap();

        let reader = SegmentReader::open(&path).unwrap();
        let rows = reader.scan(0, 1).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn values_decoded_correctly() {
        let dir = TempDir::new().unwrap();
        let path = dir.path().join("vals.seg");
        let dump = make_dump(10);
        SegmentWriter::new(&path).write(&dump).unwrap();

        let reader = SegmentReader::open(&path).unwrap();
        let rows = reader.scan_all().unwrap();
        for (i, row) in rows.iter().enumerate() {
            let val = row.values[0].unwrap();
            assert!((val - i as f64).abs() < 1e-9, "row {i}: expected {i}, got {val}");
        }
    }
}
