//! Server configuration loaded from environment variables and config file.

use serde::Deserialize;

#[derive(Debug, Deserialize, Clone)]
pub struct ServerConfig {
    #[serde(default = "default_host")]
    pub host: String,
    #[serde(default = "default_port")]
    pub port: u16,
    #[serde(default = "default_data_dir")]
    pub data_dir: String,
    #[serde(default = "default_flush_interval_ms")]
    pub flush_interval_ms: u64,
    #[serde(default = "default_max_memtable_mb")]
    pub max_memtable_mb: u64,
    #[serde(default)]
    pub log_format: LogFormat,
    #[serde(default = "default_metrics_prefix")]
    pub metrics_prefix: String,
}

#[derive(Debug, Deserialize, Clone, Default)]
#[serde(rename_all = "lowercase")]
pub enum LogFormat {
    #[default]
    Pretty,
    Json,
}

fn default_host()              -> String { "0.0.0.0".into() }
fn default_port()              -> u16    { 8086 }
fn default_data_dir()          -> String { "./fluxdb-data".into() }
fn default_flush_interval_ms() -> u64    { 5_000 }
fn default_max_memtable_mb()   -> u64    { 64 }
fn default_metrics_prefix()    -> String { "fluxdb".into() }

impl Default for ServerConfig {
    fn default() -> Self {
        Self {
            host: default_host(),
            port: default_port(),
            data_dir: default_data_dir(),
            flush_interval_ms: default_flush_interval_ms(),
            max_memtable_mb: default_max_memtable_mb(),
            log_format: LogFormat::Pretty,
            metrics_prefix: default_metrics_prefix(),
        }
    }
}

impl ServerConfig {
    pub fn from_env() -> Self {
        let mut cfg = Self::default();
        if let Ok(v) = std::env::var("FLUXDB_HOST")              { cfg.host = v; }
        if let Ok(v) = std::env::var("FLUXDB_PORT")              { cfg.port = v.parse().unwrap_or(cfg.port); }
        if let Ok(v) = std::env::var("FLUXDB_DATA_DIR")          { cfg.data_dir = v; }
        if let Ok(v) = std::env::var("FLUXDB_FLUSH_INTERVAL_MS") { cfg.flush_interval_ms = v.parse().unwrap_or(cfg.flush_interval_ms); }
        if let Ok(v) = std::env::var("FLUXDB_MAX_MEMTABLE_MB")   { cfg.max_memtable_mb = v.parse().unwrap_or(cfg.max_memtable_mb); }
        if let Ok(v) = std::env::var("FLUXDB_LOG_FORMAT")        {
            cfg.log_format = if v.to_lowercase() == "json" { LogFormat::Json } else { LogFormat::Pretty };
        }
        cfg
    }

    pub fn bind_addr(&self) -> String {
        format!("{}:{}", self.host, self.port)
    }
}
