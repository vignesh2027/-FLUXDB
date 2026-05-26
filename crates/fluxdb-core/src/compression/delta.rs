//! Delta + zigzag encoding for timestamp columns.
//!
//! Delta encoding converts absolute timestamps into differences:
//!   [1000, 1001, 1002, 1003] → base=1000, deltas=[1, 1, 1]
//!
//! Zigzag encoding maps signed integers to unsigned so small negative
//! deltas (clock corrections) stay small:
//!   0 → 0,  -1 → 1,  1 → 2,  -2 → 3,  2 → 4, …
//!
//! The two combined give very small numbers for regular time-series
//! data, which compress extremely well with any further byte-level codec.
//!
//! Wire format produced by `encode`:
//!   [base   : i64 LE  (8 bytes)]
//!   [count  : u32 LE  (4 bytes)]
//!   [deltas : varint-encoded zigzag i64, one per remaining sample]
//!
//! Varints are little-endian base-128 (same as Protocol Buffers).

use crate::error::{FluxError, FluxResult};

// ── public API ────────────────────────────────────────────────────────────────

/// Encode a slice of timestamps into a compact delta+zigzag byte buffer.
/// `timestamps` must be non-empty; the caller is responsible for pre-sorting.
pub fn encode(timestamps: &[i64]) -> FluxResult<Vec<u8>> {
    if timestamps.is_empty() {
        return Err(FluxError::Compression("cannot encode empty timestamp slice".into()));
    }

    let base = timestamps[0];
    let count = timestamps.len() as u32;

    // Upper bound: 8 (base) + 4 (count) + 10 bytes/varint * n
    let mut buf = Vec::with_capacity(12 + timestamps.len() * 3);

    buf.extend_from_slice(&base.to_le_bytes());
    buf.extend_from_slice(&count.to_le_bytes());

    let mut prev = base;
    for &ts in &timestamps[1..] {
        let delta = ts - prev;
        write_varint(zigzag_encode(delta), &mut buf);
        prev = ts;
    }

    Ok(buf)
}

/// Decode a buffer produced by `encode` back into a timestamp slice.
pub fn decode(buf: &[u8]) -> FluxResult<Vec<i64>> {
    if buf.len() < 12 {
        return Err(FluxError::DecompressionBufferTooSmall {
            need: 12,
            have: buf.len(),
        });
    }

    let base  = i64::from_le_bytes(buf[0..8].try_into().unwrap());
    let count = u32::from_le_bytes(buf[8..12].try_into().unwrap()) as usize;

    let mut out = Vec::with_capacity(count);
    out.push(base);

    let mut pos = 12usize;
    let mut prev = base;

    for _ in 1..count {
        let (zz, consumed) = read_varint(&buf[pos..])
            .ok_or_else(|| FluxError::Compression(
                format!("truncated varint at byte offset {pos}")
            ))?;
        let delta = zigzag_decode(zz);
        prev += delta;
        out.push(prev);
        pos += consumed;
    }

    Ok(out)
}

// ── zigzag helpers ────────────────────────────────────────────────────────────

#[inline]
pub fn zigzag_encode(n: i64) -> u64 {
    ((n << 1) ^ (n >> 63)) as u64
}

#[inline]
pub fn zigzag_decode(n: u64) -> i64 {
    ((n >> 1) as i64) ^ -((n & 1) as i64)
}

// ── varint helpers ────────────────────────────────────────────────────────────

/// Write a u64 as a little-endian base-128 varint into `buf`.
fn write_varint(mut value: u64, buf: &mut Vec<u8>) {
    loop {
        let byte = (value & 0x7F) as u8;
        value >>= 7;
        if value == 0 {
            buf.push(byte);
            break;
        } else {
            buf.push(byte | 0x80);
        }
    }
}

/// Read a varint from `buf`, returning `(value, bytes_consumed)`.
/// Returns `None` if the buffer is truncated.
fn read_varint(buf: &[u8]) -> Option<(u64, usize)> {
    let mut value = 0u64;
    let mut shift = 0u32;

    for (i, &byte) in buf.iter().enumerate() {
        if shift >= 64 {
            return None; // overflow
        }
        value |= ((byte & 0x7F) as u64) << shift;
        shift += 7;
        if byte & 0x80 == 0 {
            return Some((value, i + 1));
        }
    }
    None // truncated
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_regular_interval() {
        let ts: Vec<i64> = (0..1000).map(|i| 1_700_000_000_000_000_000 + i * 1_000_000).collect();
        let encoded = encode(&ts).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(decoded, ts);
    }

    #[test]
    fn round_trip_single_element() {
        let ts = vec![42i64];
        let enc = encode(&ts).unwrap();
        assert_eq!(decode(&enc).unwrap(), ts);
    }

    #[test]
    fn round_trip_irregular_with_negative_delta() {
        // Clock corrections produce negative deltas — zigzag must handle them.
        let ts = vec![1000i64, 1005, 1003, 1010, 1008];
        let enc = encode(&ts).unwrap();
        assert_eq!(decode(&enc).unwrap(), ts);
    }

    #[test]
    fn compression_ratio() {
        // 1000 timestamps at 1s intervals (delta = 1_000_000_000 → 5-byte varint each).
        // 12-byte header + 999 × 5 = 5007 bytes vs 8000 raw ≈ 37% savings.
        let ts: Vec<i64> = (0..1000).map(|i| 1_700_000_000_000_000_000i64 + i * 1_000_000_000).collect();
        let encoded = encode(&ts).unwrap();
        let raw_bytes = ts.len() * 8;
        assert!(
            encoded.len() < raw_bytes,
            "expected compressed ({}) < raw ({})",
            encoded.len(), raw_bytes
        );
    }

    #[test]
    fn zigzag_symmetry() {
        for n in [-1000i64, -1, 0, 1, 1000, i64::MAX / 2] {
            assert_eq!(zigzag_decode(zigzag_encode(n)), n);
        }
    }

    #[test]
    fn empty_slice_returns_error() {
        assert!(encode(&[]).is_err());
    }
}
