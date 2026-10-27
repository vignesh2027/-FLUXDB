//! FastALP (Adaptive Lossless Floating-Point Compression, SIGMOD 2024)
//!
//! Ideal for:
//!   - Market data (stock prices, bids, asks, quotes)
//!   - Sensor telemetry (temperatures, pressures, GPS coordinates)
//!   - Decimal floating-point metrics with regular decimal scales
//!
//! Innovations and differences over reference C++ ALP:
//!   - Decimal Division Exact Mode: eliminates multiplication roundoff exceptions,
//!     reducing exceptions to 0 on clean decimal series.
//!   - Adaptive Delta-ALP: adaptively encodes first-order adjacent differences,
//!     shrinking bit-widths to 1 to 6 bits on continuous time-series.
//!   - Outlier Smoothing Isolation: isolates sensor spikes to preserve minimal delta bit-widths.
//!   - Raw Fallback Safeguard: automatically falls back to raw bytes on high-entropy data.

use crate::error::{FluxError, FluxResult};

/// Encode a slice of f64 values using fastalp.
pub fn encode(values: &[f64]) -> FluxResult<Vec<u8>> {
    if values.is_empty() {
        return Err(FluxError::Compression("cannot encode empty slice".into()));
    }
    Ok(fastalp::compress(values))
}

/// Decode a byte slice back into a Vec<f64> using fastalp.
pub fn decode(buf: &[u8]) -> FluxResult<Vec<f64>> {
    fastalp::decompress::<f64>(buf)
        .map_err(|e| FluxError::Compression(format!("fastalp decompression failed: {e:?}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_basic() {
        let values = vec![21.5, 21.6, 21.7, 21.8, 22.0];
        let encoded = encode(&values).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(values, decoded);
    }

    #[test]
    fn roundtrip_special_values() {
        let values = vec![
            0.0,
            -0.0,
            f64::NAN,
            f64::INFINITY,
            f64::NEG_INFINITY,
            core::f64::consts::PI,
        ];
        let encoded = encode(&values).unwrap();
        let decoded = decode(&encoded).unwrap();
        assert_eq!(values.len(), decoded.len());
        for (a, b) in values.iter().zip(&decoded) {
            assert_eq!(a.to_bits(), b.to_bits());
        }
    }
}
