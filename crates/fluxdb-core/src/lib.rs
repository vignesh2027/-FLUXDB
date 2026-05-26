/// FluxDB core — storage engine, compression, query engine, retention.
///
/// Crate layout:
///   storage/     — WAL, MemTable, Segment files, compaction engine
///   compression/ — Delta, Gorilla float, RLE codecs
///   query/       — FluxQL lexer → parser → AST → planner → executor
///   retention/   — Downsampling worker and expiry scheduler
pub mod error;
pub mod types;
pub mod storage;
pub mod compression;
pub mod query;
pub mod retention;
pub mod db;
