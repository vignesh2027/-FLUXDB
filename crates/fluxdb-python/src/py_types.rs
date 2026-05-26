//! Python-facing type wrappers.

use pyo3::prelude::*;

/// A single time-series data point returned from a query.
#[pyclass]
#[derive(Clone)]
pub struct PyRow {
    #[pyo3(get)]
    pub timestamp: i64,
    #[pyo3(get)]
    pub tags: std::collections::BTreeMap<String, String>,
    #[pyo3(get)]
    pub fields: std::collections::BTreeMap<String, f64>,
}

#[pymethods]
impl PyRow {
    fn __repr__(&self) -> String {
        format!("Row(ts={}, fields={:?})", self.timestamp, self.fields)
    }
}

/// Result for a single series.
#[pyclass]
#[derive(Clone)]
pub struct PySeriesResult {
    #[pyo3(get)]
    pub measurement: String,
    #[pyo3(get)]
    pub tags: std::collections::BTreeMap<String, String>,
    #[pyo3(get)]
    pub columns: Vec<String>,
    #[pyo3(get)]
    pub rows: Vec<PyRow>,
}

#[pymethods]
impl PySeriesResult {
    fn __repr__(&self) -> String {
        format!("SeriesResult(measurement='{}', rows={})", self.measurement, self.rows.len())
    }

    pub fn to_dict(&self, py: Python<'_>) -> PyResult<PyObject> {
        let dict = pyo3::types::PyDict::new(py);
        dict.set_item("measurement", &self.measurement)?;
        dict.set_item("columns", &self.columns)?;
        let rows: Vec<_> = self.rows.iter().map(|r| {
            let d = pyo3::types::PyDict::new(py);
            let _ = d.set_item("timestamp", r.timestamp);
            let _ = d.set_item("fields", r.fields.clone());
            d
        }).collect();
        dict.set_item("rows", rows)?;
        Ok(dict.into())
    }
}

/// Full query result.
#[pyclass]
#[derive(Clone)]
pub struct PyQueryResult {
    #[pyo3(get)]
    pub results: Vec<PySeriesResult>,
}

#[pymethods]
impl PyQueryResult {
    fn __repr__(&self) -> String {
        format!("QueryResult({} series)", self.results.len())
    }

    pub fn total_rows(&self) -> usize {
        self.results.iter().map(|r| r.rows.len()).sum()
    }
}
