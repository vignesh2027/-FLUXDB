//! FluxDB CLI — command-line interface for the FluxDB time-series database.

mod commands;
mod output;

use clap::{Parser, Subcommand};

#[derive(Parser)]
#[command(
    name = "fluxdb",
    version,
    about = "FluxDB — the time-series database developers actually love",
    long_about = None,
)]
struct Cli {
    /// Server URL (overrides FLUXDB_HOST env var)
    #[arg(short = 'H', long, default_value = "http://localhost:8086", env = "FLUXDB_HOST")]
    host: String,

    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Write a data point to FluxDB
    Write {
        /// Measurement name
        measurement: String,
        /// Field values as key=value (e.g. usage=0.42)
        #[arg(short, long = "field", value_name = "KEY=VALUE")]
        fields: Vec<String>,
        /// Tag values as key=value (e.g. host=web01)
        #[arg(short, long = "tag", value_name = "KEY=VALUE")]
        tags: Vec<String>,
        /// Unix nanosecond timestamp (default: now)
        #[arg(short, long)]
        timestamp: Option<i64>,
    },

    /// Execute a FluxQL query
    Query {
        /// FluxQL query string
        sql: String,
        /// Output format
        #[arg(short, long, default_value = "table")]
        format: commands::query::OutputFormat,
    },

    /// List all series
    Series {
        /// Output format
        #[arg(short, long, default_value = "table")]
        format: commands::query::OutputFormat,
    },

    /// Run a write throughput benchmark
    Bench {
        /// Number of points to write
        #[arg(short, long, default_value = "10000")]
        count: u64,
        /// Batch size per HTTP request
        #[arg(short, long, default_value = "500")]
        batch_size: usize,
        /// Measurement name
        #[arg(short, long, default_value = "bench")]
        measurement: String,
    },

    /// Import data from a line-protocol or CSV file
    Import {
        /// File to import
        file: std::path::PathBuf,
        /// Lines per HTTP request
        #[arg(short, long, default_value = "1000")]
        batch_size: usize,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Command::Write { measurement, fields, tags, timestamp } => {
            commands::write::run(commands::write::WriteOpts {
                host: cli.host, measurement, fields, tags, timestamp,
            }).await?;
        }
        Command::Query { sql, format } => {
            commands::query::run(commands::query::QueryOpts {
                host: cli.host, sql, format,
            }).await?;
        }
        Command::Series { format } => {
            commands::series::run(commands::series::SeriesOpts {
                host: cli.host, format,
            }).await?;
        }
        Command::Bench { count, batch_size, measurement } => {
            commands::bench::run(commands::bench::BenchOpts {
                host: cli.host, count, batch_size, measurement,
            }).await?;
        }
        Command::Import { file, batch_size } => {
            commands::import::run(commands::import::ImportOpts {
                host: cli.host, file, batch_size,
            }).await?;
        }
    }

    Ok(())
}
