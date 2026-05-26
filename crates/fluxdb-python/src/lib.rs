//! FluxDB Python bindings — PyO3-based extension module.

mod py_db;
mod py_types;

use pyo3::prelude::*;

use py_db::PyDB;
use py_types::{PyQueryResult, PyRow, PySeriesResult};

#[pymodule]
fn fluxdb(m: &Bound<'_, PyModule>) -> PyResult<()> {
    m.add_class::<PyDB>()?;
    m.add_class::<PyRow>()?;
    m.add_class::<PySeriesResult>()?;
    m.add_class::<PyQueryResult>()?;
    Ok(())
}
