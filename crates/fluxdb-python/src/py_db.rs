//! Python-facing DB wrapper.

use std::collections::{BTreeMap, HashMap};
use std::path::Path;

use pyo3::prelude::*;
use pyo3::exceptions::PyRuntimeError;

use fluxdb_core::db::DB;
use fluxdb_core::query::executor::Executor;
use fluxdb_core::types::{SeriesKey, Value, WriteEntry};

use crate::py_types::{PyQueryResult, PyRow, PySeriesResult};

#[pyclass]
pub struct PyDB {
    db: DB,
}

#[pymethods]
impl PyDB {
    /// Open or create a FluxDB database at the given path.
    #[new]
    pub fn open(path: &str) -> PyResult<Self> {
        DB::open(Path::new(path))
            .map(|db| PyDB { db })
            .map_err(|e| PyRuntimeError::new_err(e.to_string()))
    }

    /// Write a single data point.
    /// `tags` and `fields` are Python dicts.
    #[pyo3(signature = (measurement, fields, tags=None, timestamp=None))]
    pub fn write(
        &self,
        measurement: &str,
        fields: HashMap<String, f64>,
        tags: Option<HashMap<String, String>>,
        timestamp: Option<i64>,
    ) -> PyResult<()> {
        let ts = timestamp.unwrap_or_else(fluxdb_core::types::ts::now);
        let mut key = SeriesKey::new(measurement);
        if let Some(t) = tags {
            for (k, v) in &t { key = key.with_tag(k, v); }
        }
        let mut entry = WriteEntry::new(key, ts);
        for (k, v) in &fields { entry = entry.with_field(k, *v); }
        self.db.write(entry).map_err(|e| PyRuntimeError::new_err(e.to_string()))
    }

    /// Execute a FluxQL query and return results.
    pub fn query(&self, sql: &str) -> PyResult<PyQueryResult> {
        let executor = Executor::new(&self.db);
        let result = executor.execute(sql).map_err(|e| PyRuntimeError::new_err(e.to_string()))?;

        let results = result.results.into_iter().map(|sr| {
            let series_tags: BTreeMap<String, String> = sr.series.tags.iter()
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect();
            let rows = sr.rows.iter().map(|r| PyRow {
                timestamp: r.timestamp,
                tags: series_tags.clone(),
                fields: r.fields.iter()
                    .filter_map(|(k, v)| {
                        if let Value::Float(f) = v { Some((k.clone(), *f)) } else { None }
                    })
                    .collect(),
            }).collect();
            PySeriesResult {
                measurement: sr.series.measurement.clone(),
                tags: series_tags,
                columns: sr.columns.clone(),
                rows,
            }
        }).collect();

        Ok(PyQueryResult { results })
    }

    /// Flush memtable to disk.
    pub fn flush(&self) -> PyResult<()> {
        self.db.flush().map(|_| ()).map_err(|e| PyRuntimeError::new_err(e.to_string()))
    }

    /// List all series.
    pub fn series(&self) -> Vec<String> {
        self.db.series().into_iter().map(|k| k.to_string_key()).collect()
    }

    /// Total data point count.
    pub fn point_count(&self) -> u64 {
        self.db.point_count()
    }

    fn __repr__(&self) -> String {
        format!("FluxDB(series={}, points={})", self.db.series().len(), self.db.point_count())
    }
}
