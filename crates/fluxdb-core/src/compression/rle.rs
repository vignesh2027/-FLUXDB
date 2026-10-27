//! Run-Length Encoding (RLE) for repeated float values.
//!
//! Ideal for:
//!   - Boolean fields (0/1 runs)
//!   - Sensor data that flatlines during idle periods
//!   - Downsampled data with many repeated aggregates
//!
//! Wire format:
//!   [count  : u32 LE  (4 bytes)] — total number of values
//!   For each run:
//!     [value  : f64 LE  (8 bytes)]
//!     [run_len: u32 LE  (4 bytes)] — how many consecutive times this value appears
//!
//! Runs are sorted in the order they appear, so decoding is a single pass.

use crate::error::{FluxError, FluxResult};

// ── encoder ───────────────────────────────────────────────────────────────────

/// Encode a slice of f64 values using run-length encoding.
pub fn encode(values: &[f64]) -> FluxResult<Vec<u8>> {
    if values.is_empty() {
        return Err(FluxError::Compression("cannot encode empty slice".into()));
    }

    let total = values.len() as u32;
    // Worst case: all unique → 12 bytes per run + 4 header
    let mut buf = Vec::with_capacity(4 + values.len() * 12);
    buf.extend_from_slice(&total.to_le_bytes());

    let mut i = 0usize;
    while i < values.len() {
        let run_val = values[i];
        let start = i;
        // Advance while the bit pattern matches (handles NaN equality correctly).
        while i < values.len() && values[i].to_bits() == run_val.to_bits() {
            i += 1;
        }
        let run_len = (i - start) as u32;
        buf.extend_from_slice(&run_val.to_bits().to_le_bytes());
        buf.extend_from_slice(&run_len.to_le_bytes());
    }

    Ok(buf)
}

/// Decode a buffer produced by `encode`.
pub fn decode(buf: &[u8]) -> FluxResult<Vec<f64>> {
    if buf.len() < 4 {
        return Err(FluxError::DecompressionBufferTooSmall {
            need: 4,
            have: buf.len(),
        });
    }

    let total = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
    let mut out = Vec::with_capacity(total);
    let mut pos = 4usize;

    while out.len() < total {
        if pos + 12 > buf.len() {
            return Err(FluxError::Compression(format!(
                "truncated RLE stream at byte {pos}: need 12 more bytes"
            )));
        }
        let bits = u64::from_le_bytes(buf[pos..pos + 8].try_into().unwrap());
        let run_len = u32::from_le_bytes(buf[pos + 8..pos + 12].try_into().unwrap()) as usize;
        pos += 12;

        let val = f64::from_bits(bits);
        for _ in 0..run_len {
            out.push(val);
        }
    }

    Ok(out)
}

/// Returns the compression ratio improvement as a fraction in `[0, 1)`.
/// A ratio of `0.9` means the encoded output is 10% the size of raw bytes.
/// Use this to decide whether RLE is worth applying for a given column.
pub fn estimate_ratio(values: &[f64]) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut runs = 1usize;
    for i in 1..values.len() {
        if values[i].to_bits() != values[i - 1].to_bits() {
            runs += 1;
        }
    }
    // Each run = 12 bytes; raw = 8 bytes/value
    let rle_bytes  = 4 + runs * 12;
    let raw_bytes  = values.len() * 8;
    1.0 - (rle_bytes as f64 / raw_bytes as f64)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(v: &[f64]) {
        let enc = encode(v).unwrap();
        let dec = decode(&enc).unwrap();
        assert_eq!(dec.len(), v.len());
        for (a, b) in v.iter().zip(dec.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn constant_run() {
        round_trip(&vec![1.0; 1000]);
    }

    #[test]
    fn alternating_values() {
        let v: Vec<f64> = (0..200).map(|i| if i % 2 == 0 { 0.0 } else { 1.0 }).collect();
        round_trip(&v);
    }

    #[test]
    fn single_value() {
        round_trip(&[42.0]);
    }

    #[test]
    fn all_unique() {
        let v: Vec<f64> = (0..100).map(|i| i as f64).collect();
        round_trip(&v);
    }

    #[test]
    fn special_floats() {
        round_trip(&[f64::NAN, f64::NAN, f64::INFINITY, 0.0, 0.0, 0.0]);
    }

    #[test]
    fn constant_stream_ratio() {
        let v = vec![0.5f64; 1000];
        let enc = encode(&v).unwrap();
        // One run → 4 + 12 = 16 bytes vs 8000 raw → ratio ≈ 0.998
        assert!(enc.len() < 20, "constant stream should be tiny: {}", enc.len());
    }

    #[test]
    fn estimate_ratio_constant() {
        let v = vec![core::f64::consts::PI; 1000];
        let r = estimate_ratio(&v);
        assert!(r > 0.99, "expected >99% savings for constant, got {r:.3}");
    }

    #[test]
    fn estimate_ratio_all_unique() {
        let v: Vec<f64> = (0..100).map(|i| i as f64).collect();
        let r = estimate_ratio(&v);
        // RLE expands unique data (12 bytes/run vs 8 bytes/value) → negative ratio
        assert!(r < 0.0, "expected negative ratio for all-unique, got {r:.3}");
    }

    #[test]
    fn empty_returns_error() {
        assert!(encode(&[]).is_err());
    }
}
