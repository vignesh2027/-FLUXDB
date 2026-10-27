//! Gorilla float compression — Facebook's algorithm from the 2015 VLDB paper
//! "Gorilla: A Fast, Scalable, In-Memory Time Series Database".
//!
//! Core idea: XOR consecutive f64 values. When values change slowly the XOR
//! is dominated by leading and trailing zero bits, so only the "meaningful"
//! middle bits need to be stored.
//!
//! Encoding per value (after the first):
//!   Case A — XOR == 0 (value unchanged): write 1 control bit `0`.
//!   Case B — XOR fits in the previous [leading, trailing] window:
//!             write 2 control bits `10`, then the meaningful bits.
//!   Case C — new window needed: write 2 control bits `11`, then
//!             5 bits for leading-zero count, 6 bits for length of
//!             meaningful block, then the block bits.
//!
//! Wire format:
//!   [count  : u32 LE  (4 bytes)]
//!   [first  : u64 LE  (8 bytes, raw IEEE-754)]
//!   [bit-packed stream for remaining values]
//!   [padding to byte boundary at end]

use crate::error::{FluxError, FluxResult};

// ── bit-level writer ──────────────────────────────────────────────────────────

struct BitWriter {
    buf: Vec<u8>,
    /// Current byte being assembled.
    current: u8,
    /// Number of bits filled in `current` (0–7).
    bit_pos: u8,
}

impl BitWriter {
    fn new() -> Self {
        Self { buf: Vec::new(), current: 0, bit_pos: 0 }
    }

    /// Write `n` bits from the least-significant end of `value` (n ≤ 64).
    fn write_bits(&mut self, value: u64, n: u8) {
        for i in (0..n).rev() {
            let bit = ((value >> i) & 1) as u8;
            self.current |= bit << (7 - self.bit_pos);
            self.bit_pos += 1;
            if self.bit_pos == 8 {
                self.buf.push(self.current);
                self.current = 0;
                self.bit_pos = 0;
            }
        }
    }

    /// Flush any remaining partial byte (zero-padded).
    fn finish(mut self) -> Vec<u8> {
        if self.bit_pos > 0 {
            self.buf.push(self.current);
        }
        self.buf
    }
}

// ── bit-level reader ──────────────────────────────────────────────────────────

struct BitReader<'a> {
    buf: &'a [u8],
    byte_pos: usize,
    bit_pos: u8, // 0 = MSB of current byte
}

impl<'a> BitReader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, byte_pos: 0, bit_pos: 0 }
    }

    /// Read `n` bits, returning them in the LSBs of a u64.
    fn read_bits(&mut self, n: u8) -> Option<u64> {
        let mut result = 0u64;
        for _ in 0..n {
            if self.byte_pos >= self.buf.len() {
                return None;
            }
            let byte = self.buf[self.byte_pos];
            let bit = ((byte >> (7 - self.bit_pos)) & 1) as u64;
            result = (result << 1) | bit;
            self.bit_pos += 1;
            if self.bit_pos == 8 {
                self.bit_pos = 0;
                self.byte_pos += 1;
            }
        }
        Some(result)
    }
}

// ── helpers ───────────────────────────────────────────────────────────────────

/// Extract the `n` meaningful bits from `value`, handling n == 64 without overflow.
#[inline]
fn extract_bits(value: u64, shift: u8, n: u8) -> u64 {
    let shifted = value >> shift;
    if n >= 64 { shifted } else { shifted & ((1u64 << n) - 1) }
}

// ── encoder ───────────────────────────────────────────────────────────────────

/// Compress a slice of f64 values using the Gorilla XOR algorithm.
pub fn encode(values: &[f64]) -> FluxResult<Vec<u8>> {
    if values.is_empty() {
        return Err(FluxError::Compression("cannot encode empty float slice".into()));
    }

    let count = values.len() as u32;
    let mut header = Vec::with_capacity(12);
    header.extend_from_slice(&count.to_le_bytes());
    header.extend_from_slice(&values[0].to_bits().to_le_bytes());

    let mut bw = BitWriter::new();

    let mut prev_val  = values[0].to_bits();
    let mut prev_lead = 0u8;
    let mut prev_trail= 0u8;
    // A "window" is valid once we've written at least one case-C block.
    let mut has_window = false;

    for &v in &values[1..] {
        let cur = v.to_bits();
        let xor = prev_val ^ cur;

        if xor == 0 {
            // Case A: identical value — 1 control bit `0`
            bw.write_bits(0, 1);
        } else {
            let lead  = xor.leading_zeros()  as u8;
            let trail = xor.trailing_zeros() as u8;
            let meaningful_bits = 64 - lead - trail;

            // Case B: fits in the previous window
            if has_window
                && lead  >= prev_lead
                && trail >= prev_trail
            {
                let block_len = 64 - prev_lead - prev_trail;
                let block = extract_bits(xor, prev_trail, block_len);
                bw.write_bits(0b10, 2);
                bw.write_bits(block, block_len);
            } else {
                // Case C: new window
                let block = extract_bits(xor, trail, meaningful_bits);
                bw.write_bits(0b11, 2);
                bw.write_bits(lead  as u64, 5);
                // Encode length as (meaningful_bits - 1) in 6 bits; 63 encodes 64.
                bw.write_bits((meaningful_bits - 1) as u64, 6);
                bw.write_bits(block, meaningful_bits);
                prev_lead  = lead;
                prev_trail = trail;
                has_window = true;
            }
        }

        prev_val = cur;
    }

    let mut out = header;
    out.extend(bw.finish());
    Ok(out)
}

// ── decoder ───────────────────────────────────────────────────────────────────

/// Decompress a buffer produced by `encode`.
pub fn decode(buf: &[u8]) -> FluxResult<Vec<f64>> {
    if buf.len() < 12 {
        return Err(FluxError::DecompressionBufferTooSmall {
            need: 12,
            have: buf.len(),
        });
    }

    let count = u32::from_le_bytes(buf[0..4].try_into().unwrap()) as usize;
    let first = f64::from_bits(u64::from_le_bytes(buf[4..12].try_into().unwrap()));

    let mut out = Vec::with_capacity(count);
    out.push(first);

    let mut br = BitReader::new(&buf[12..]);
    let mut prev_val  = first.to_bits();
    let mut prev_lead = 0u8;
    let mut prev_trail= 0u8;
    let mut has_window = false;

    for _ in 1..count {
        let ctrl_bit = br.read_bits(1)
            .ok_or_else(|| FluxError::Compression("truncated gorilla stream".into()))?;

        let xor = if ctrl_bit == 0 {
            // Case A
            0u64
        } else {
            let ctrl2 = br.read_bits(1)
                .ok_or_else(|| FluxError::Compression("truncated gorilla stream".into()))?;

            if ctrl2 == 0 && has_window {
                // Case B: reuse previous window
                let block_len = 64 - prev_lead - prev_trail;
                let block = br.read_bits(block_len)
                    .ok_or_else(|| FluxError::Compression("truncated gorilla case-B block".into()))?;
                block << prev_trail
            } else {
                // Case C: new window
                let lead_bits = br.read_bits(5)
                    .ok_or_else(|| FluxError::Compression("truncated gorilla lead count".into()))?;
                let len_minus1 = br.read_bits(6)
                    .ok_or_else(|| FluxError::Compression("truncated gorilla block length".into()))?;
                let block_len = (len_minus1 + 1) as u8;
                let trail = 64 - lead_bits as u8 - block_len;
                let block = br.read_bits(block_len)
                    .ok_or_else(|| FluxError::Compression("truncated gorilla case-C block".into()))?;
                prev_lead  = lead_bits as u8;
                prev_trail = trail;
                has_window = true;
                block << trail
            }
        };

        prev_val ^= xor;
        out.push(f64::from_bits(prev_val));
    }

    Ok(out)
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;

    fn round_trip(values: &[f64]) {
        let enc = encode(values).unwrap();
        let dec = decode(&enc).unwrap();
        assert_eq!(dec.len(), values.len());
        for (a, b) in values.iter().zip(dec.iter()) {
            // Use bit-exact comparison (handles NaN, ±0, ±inf).
            assert_eq!(a.to_bits(), b.to_bits(), "mismatch: {a} vs {b}");
        }
    }

    #[test]
    fn constant_values() {
        // All identical → only case-A bits, tiny output.
        round_trip(&vec![core::f64::consts::PI; 1000]);
    }

    #[test]
    fn monotone_increasing() {
        let v: Vec<f64> = (0..500).map(|i| i as f64 * 0.001).collect();
        round_trip(&v);
    }

    #[test]
    fn single_value() {
        round_trip(&[42.0]);
    }

    #[test]
    fn special_floats() {
        round_trip(&[f64::NAN, f64::INFINITY, f64::NEG_INFINITY, 0.0, -0.0]);
    }

    #[test]
    fn compression_ratio_constant() {
        let v = vec![0.5f64; 1000];
        let enc = encode(&v).unwrap();
        let raw = v.len() * 8;
        // Constant stream: 12-byte header + ~125 bytes (1 bit/value) → << 20% of raw
        assert!(
            enc.len() < raw / 5,
            "constant stream should be < 20% of raw: got {} vs raw {}",
            enc.len(), raw
        );
    }

    #[test]
    fn cpu_usage_simulation() {
        // Realistic CPU usage 0..1, small sinusoidal variations.
        // Gorilla compresses smooth f64 data, but the XOR of neighbouring
        // sine values still has significant mantissa churn — verify correct
        // round-trip and that we at least don't expand the data.
        let v: Vec<f64> = (0..1000)
            .map(|i| 0.5 + 0.1 * ((i as f64 * 0.1).sin()))
            .collect();
        round_trip(&v);

        let enc = encode(&v).unwrap();
        let raw = v.len() * 8;
        assert!(
            enc.len() <= raw,
            "gorilla must not expand smooth data: {} > raw {}",
            enc.len(), raw
        );
    }

    #[test]
    fn empty_returns_error() {
        assert!(encode(&[]).is_err());
    }
}
