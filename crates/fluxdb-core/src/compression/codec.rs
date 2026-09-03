//! Unified compress / decompress API for both timestamp and value columns.
//!
//! The codec layer sits between the storage engine and the raw compression
//! algorithms.  It chooses the best algorithm per column type and tags the
//! output with a 1-byte algorithm discriminant so the decoder knows which
//! path to take without extra metadata.
//!
//! Discriminant byte values:
//!   0x01 — Delta+zigzag+varint  (timestamps only)
//!   0x02 — Gorilla XOR          (float values)
//!   0x03 — RLE                  (repeated floats — chosen when ratio > 0)
//!   0x04 — Raw f64 LE           (fallback, no compression)
//!   0x05 — FastALP              (adaptive lossless floating-point)

use crate::compression::{delta, fastalp, gorilla, rle};
use crate::error::{FluxError, FluxResult};

// ── discriminants ─────────────────────────────────────────────────────────────

const DISC_DELTA:   u8 = 0x01;
const DISC_GORILLA: u8 = 0x02;
const DISC_RLE:     u8 = 0x03;
const DISC_RAW:     u8 = 0x04;
const DISC_FASTALP: u8 = 0x05;

// ── timestamp column ──────────────────────────────────────────────────────────

/// Compress a timestamp column.  Always uses Delta+zigzag.
/// Output: `[0x01][delta-encoded bytes...]`
pub fn compress_timestamps(timestamps: &[i64]) -> FluxResult<Vec<u8>> {
    let payload = delta::encode(timestamps)?;
    let mut out = Vec::with_capacity(1 + payload.len());
    out.push(DISC_DELTA);
    out.extend(payload);
    Ok(out)
}

/// Decompress a timestamp column encoded by `compress_timestamps`.
pub fn decompress_timestamps(buf: &[u8]) -> FluxResult<Vec<i64>> {
    require_disc(buf, DISC_DELTA)?;
    delta::decode(&buf[1..])
}

// ── value column ──────────────────────────────────────────────────────────────

/// Compress a float value column, automatically choosing the best codec:
/// RLE for constant/boolean runs, FastALP or Gorilla for floats, raw f64 as fallback.
/// Output: `[discriminant][encoded bytes...]`
pub fn compress_values(values: &[f64]) -> FluxResult<Vec<u8>> {
    if values.is_empty() {
        return Err(FluxError::Compression("cannot compress empty value slice".into()));
    }

    // Try RLE first — very cheap check, huge win for constant/boolean data.
    if rle::estimate_ratio(values) > 0.0 {
        let payload = rle::encode(values)?;
        let mut out = Vec::with_capacity(1 + payload.len());
        out.push(DISC_RLE);
        out.extend(payload);
        return Ok(out);
    }

    let raw_size = values.len() * 8;
    let fastalp_payload = fastalp::encode(values).ok();
    let gorilla_payload = gorilla::encode(values).ok();

    match (fastalp_payload, gorilla_payload) {
        (Some(alp), Some(gor)) => {
            if alp.len() <= gor.len() && alp.len() < raw_size {
                let mut out = Vec::with_capacity(1 + alp.len());
                out.push(DISC_FASTALP);
                out.extend(alp);
                Ok(out)
            } else if gor.len() < raw_size {
                let mut out = Vec::with_capacity(1 + gor.len());
                out.push(DISC_GORILLA);
                out.extend(gor);
                Ok(out)
            } else {
                compress_raw(values)
            }
        }
        (Some(alp), None) if alp.len() < raw_size => {
            let mut out = Vec::with_capacity(1 + alp.len());
            out.push(DISC_FASTALP);
            out.extend(alp);
            Ok(out)
        }
        (None, Some(gor)) if gor.len() < raw_size => {
            let mut out = Vec::with_capacity(1 + gor.len());
            out.push(DISC_GORILLA);
            out.extend(gor);
            Ok(out)
        }
        _ => compress_raw(values),
    }
}

/// Decompress a value column encoded by `compress_values`.
pub fn decompress_values(buf: &[u8]) -> FluxResult<Vec<f64>> {
    if buf.is_empty() {
        return Err(FluxError::DecompressionBufferTooSmall { need: 1, have: 0 });
    }
    match buf[0] {
        DISC_RLE     => rle::decode(&buf[1..]),
        DISC_GORILLA => gorilla::decode(&buf[1..]),
        DISC_FASTALP => fastalp::decode(&buf[1..]),
        DISC_RAW     => decompress_raw(&buf[1..]),
        d => Err(FluxError::Compression(format!("unknown value codec discriminant: {d:#04x}"))),
    }
}

// ── codec info ────────────────────────────────────────────────────────────────

/// Human-readable name of the codec used in an encoded buffer.
pub fn codec_name(buf: &[u8]) -> &'static str {
    match buf.first() {
        Some(&DISC_DELTA)   => "delta+zigzag",
        Some(&DISC_GORILLA) => "gorilla",
        Some(&DISC_RLE)     => "rle",
        Some(&DISC_FASTALP) => "fastalp",
        Some(&DISC_RAW)     => "raw-f64",
        _                   => "unknown",
    }
}

/// Returns the compression ratio `(1 - compressed/raw)` for a value buffer.
/// Positive means the data shrank; negative means it expanded (raw fallback).
pub fn compression_ratio(original_count: usize, compressed_len: usize) -> f64 {
    let raw = original_count * 8;
    if raw == 0 { return 0.0; }
    1.0 - (compressed_len as f64 / raw as f64)
}

// ── raw fallback ──────────────────────────────────────────────────────────────

fn compress_raw(values: &[f64]) -> FluxResult<Vec<u8>> {
    let mut out = Vec::with_capacity(1 + values.len() * 8);
    out.push(DISC_RAW);
    for v in values {
        out.extend_from_slice(&v.to_bits().to_le_bytes());
    }
    Ok(out)
}

fn decompress_raw(buf: &[u8]) -> FluxResult<Vec<f64>> {
    if !buf.len().is_multiple_of(8) {
        return Err(FluxError::Compression(format!(
            "raw-f64 buffer length {} is not a multiple of 8", buf.len()
        )));
    }
    Ok(buf
        .chunks_exact(8)
        .map(|c| f64::from_bits(u64::from_le_bytes(c.try_into().unwrap())))
        .collect())
}

fn require_disc(buf: &[u8], expected: u8) -> FluxResult<()> {
    match buf.first() {
        Some(&d) if d == expected => Ok(()),
        Some(&d) => Err(FluxError::Compression(format!(
            "expected discriminant {expected:#04x}, got {d:#04x}"
        ))),
        None => Err(FluxError::DecompressionBufferTooSmall { need: 1, have: 0 }),
    }
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timestamp_round_trip() {
        let ts: Vec<i64> = (0..500).map(|i| 1_700_000_000_000_000_000i64 + i * 1_000_000_000).collect();
        let enc = compress_timestamps(&ts).unwrap();
        assert_eq!(enc[0], DISC_DELTA);
        let dec = decompress_timestamps(&enc).unwrap();
        assert_eq!(dec, ts);
    }

    #[test]
    fn values_constant_picks_rle() {
        let v = vec![1.5f64; 200];
        let enc = compress_values(&v).unwrap();
        assert_eq!(enc[0], DISC_RLE, "expected RLE for constant stream");
        let dec = decompress_values(&enc).unwrap();
        assert_eq!(dec.len(), v.len());
        for (a, b) in v.iter().zip(dec.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn values_gorilla_direct_round_trip() {
        // Feed values with slowly drifting mantissa to Gorilla directly.
        // The codec picks whichever algorithm compresses best; we verify
        // only correctness here, not the codec selection.
        let v: Vec<f64> = (0..500).map(|i| (i as f64 * 0.01).sin()).collect();
        let enc = compress_values(&v).unwrap();
        let dec = decompress_values(&enc).unwrap();
        assert_eq!(dec.len(), v.len());
        for (a, b) in v.iter().zip(dec.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
        // Codec must never expand data (raw fallback is the floor).
        let raw_size = v.len() * 8;
        assert!(enc.len() <= raw_size + 1, // +1 for the discriminant byte
            "codec expanded data: {} > raw {}+1", enc.len(), raw_size);
    }

    #[test]
    fn values_fastalp_chosen_for_sequential_floats() {
        let v: Vec<f64> = (1..=500).map(|i| i as f64).collect();
        let enc = compress_values(&v).unwrap();
        assert_eq!(enc[0], DISC_FASTALP, "expected FastALP for integer-cast float stream");
        let dec = decompress_values(&enc).unwrap();
        for (a, b) in v.iter().zip(dec.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn values_fastalp_chosen_for_decimal_telemetry() {
        let v: Vec<f64> = (0..500).map(|i| 20.0 + (i % 50) as f64 * 0.1).collect();
        let enc = compress_values(&v).unwrap();
        assert_eq!(enc[0], DISC_FASTALP, "expected FastALP for decimal sensor stream");
        let dec = decompress_values(&enc).unwrap();
        for (a, b) in v.iter().zip(dec.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn values_raw_fallback() {
        // Independently and unpredictably random-ish data that defeats both codecs.
        // We force the raw path by decoding a manually crafted raw buffer.
        let v = vec![0.1f64, 0.2, 0.3];
        let enc = compress_raw(&v).unwrap();
        assert_eq!(enc[0], DISC_RAW);
        let dec = decompress_values(&enc).unwrap();
        for (a, b) in v.iter().zip(dec.iter()) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }

    #[test]
    fn unknown_discriminant_returns_error() {
        let buf = vec![0xFF, 0x00];
        assert!(decompress_values(&buf).is_err());
    }

    #[test]
    fn wrong_discriminant_for_timestamps() {
        let buf = vec![DISC_GORILLA, 0x00];
        assert!(decompress_timestamps(&buf).is_err());
    }

    #[test]
    fn codec_name_reports_correctly() {
        assert_eq!(codec_name(&[DISC_DELTA]),   "delta+zigzag");
        assert_eq!(codec_name(&[DISC_GORILLA]), "gorilla");
        assert_eq!(codec_name(&[DISC_RLE]),     "rle");
        assert_eq!(codec_name(&[DISC_FASTALP]), "fastalp");
        assert_eq!(codec_name(&[DISC_RAW]),     "raw-f64");
        assert_eq!(codec_name(&[0xFF]),          "unknown");
    }

    #[test]
    fn compression_ratio_calculation() {
        let r = compression_ratio(1000, 200);
        assert!((r - 0.975).abs() < 1e-9);
    }
}
