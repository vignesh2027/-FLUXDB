use std::path::PathBuf;
use thiserror::Error;

/// All errors that FluxDB can produce.
#[derive(Debug, Error)]
pub enum FluxError {
    // ── I/O ──────────────────────────────────────────────────────────────────
    #[error("I/O error on path {path:?}: {source}")]
    Io {
        path: Option<PathBuf>,
        #[source]
        source: std::io::Error,
    },

    // ── WAL ──────────────────────────────────────────────────────────────────
    #[error("WAL is corrupt at offset {offset}: {reason}")]
    WalCorrupt { offset: u64, reason: String },

    #[error("WAL entry checksum mismatch (expected {expected:#010x}, got {actual:#010x})")]
    WalChecksum { expected: u32, actual: u32 },

    // ── Segment ───────────────────────────────────────────────────────────────
    #[error("segment file has invalid magic bytes (got {got:?})")]
    InvalidMagic { got: [u8; 8] },

    #[error("unsupported segment version {version}")]
    UnsupportedVersion { version: u8 },

    #[error("segment checksum mismatch in block {block_index}")]
    SegmentChecksum { block_index: usize },

    #[error("segment index is out of bounds (offset {offset} in file of {file_size} bytes)")]
    IndexOutOfBounds { offset: u64, file_size: u64 },

    // ── Compression ───────────────────────────────────────────────────────────
    #[error("compression error: {0}")]
    Compression(String),

    #[error("decompression error: buffer too small (need {need}, have {have})")]
    DecompressionBufferTooSmall { need: usize, have: usize },

    // ── Query ─────────────────────────────────────────────────────────────────
    #[error("query parse error at position {pos}: {msg}")]
    ParseError { pos: usize, msg: String },

    #[error("unknown aggregate function '{name}'")]
    UnknownAggregate { name: String },

    #[error("unknown series '{name}'")]
    UnknownSeries { name: String },

    #[error("type mismatch: expected {expected}, got {actual}")]
    TypeMismatch { expected: String, actual: String },

    // ── Retention ─────────────────────────────────────────────────────────────
    #[error("invalid retention duration '{0}'")]
    InvalidDuration(String),

    #[error("downsampling source series '{series}' not found")]
    DownsampleSourceMissing { series: String },

    // ── Serialization ─────────────────────────────────────────────────────────
    #[error("serialization error: {0}")]
    Serialize(String),

    #[error("deserialization error: {0}")]
    Deserialize(String),

    // ── General ───────────────────────────────────────────────────────────────
    #[error("database is read-only")]
    ReadOnly,

    #[error("database is already open at {path:?}")]
    AlreadyOpen { path: PathBuf },

    #[error("{0}")]
    Other(String),
}

/// Convenience alias used throughout the crate.
pub type FluxResult<T> = Result<T, FluxError>;

// ── From impls ────────────────────────────────────────────────────────────────

impl FluxError {
    /// Wrap a plain `std::io::Error` with no path context.
    pub fn io(source: std::io::Error) -> Self {
        Self::Io { path: None, source }
    }

    /// Wrap a `std::io::Error` and attach the file path for better diagnostics.
    pub fn io_path(path: impl Into<PathBuf>, source: std::io::Error) -> Self {
        Self::Io { path: Some(path.into()), source }
    }
}

impl From<std::io::Error> for FluxError {
    fn from(e: std::io::Error) -> Self {
        Self::io(e)
    }
}

impl From<bincode::Error> for FluxError {
    fn from(e: bincode::Error) -> Self {
        Self::Deserialize(e.to_string())
    }
}
