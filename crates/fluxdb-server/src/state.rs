//! Shared application state injected into every route handler.

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use fluxdb_core::db::DB;

use crate::config::ServerConfig;

#[derive(Clone)]
pub struct AppState {
    pub db: Arc<DB>,
    pub config: Arc<ServerConfig>,
    pub metrics: Arc<Metrics>,
}

pub struct Metrics {
    pub writes_total: AtomicU64,
    pub write_errors: AtomicU64,
    pub queries_total: AtomicU64,
    pub query_errors: AtomicU64,
    pub bytes_written: AtomicU64,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            writes_total:  AtomicU64::new(0),
            write_errors:  AtomicU64::new(0),
            queries_total: AtomicU64::new(0),
            query_errors:  AtomicU64::new(0),
            bytes_written: AtomicU64::new(0),
        }
    }
}

impl Metrics {
    pub fn inc_writes(&self)                   { self.writes_total.fetch_add(1, Ordering::Relaxed); }
    pub fn inc_write_errors(&self)             { self.write_errors.fetch_add(1, Ordering::Relaxed); }
    pub fn inc_queries(&self)                  { self.queries_total.fetch_add(1, Ordering::Relaxed); }
    pub fn inc_query_errors(&self)             { self.query_errors.fetch_add(1, Ordering::Relaxed); }
    pub fn add_bytes_written(&self, n: u64)    { self.bytes_written.fetch_add(n, Ordering::Relaxed); }

    pub fn writes_total(&self)  -> u64 { self.writes_total.load(Ordering::Relaxed) }
    pub fn write_errors(&self)  -> u64 { self.write_errors.load(Ordering::Relaxed) }
    pub fn queries_total(&self) -> u64 { self.queries_total.load(Ordering::Relaxed) }
    pub fn query_errors(&self)  -> u64 { self.query_errors.load(Ordering::Relaxed) }
    pub fn bytes_written(&self) -> u64 { self.bytes_written.load(Ordering::Relaxed) }
}

impl AppState {
    pub fn new(db: Arc<DB>, config: ServerConfig) -> Self {
        Self {
            db,
            config: Arc::new(config),
            metrics: Arc::new(Metrics::default()),
        }
    }
}
