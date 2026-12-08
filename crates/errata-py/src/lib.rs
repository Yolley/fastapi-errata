//! `fastapi_errata._native`: the scanner as a CPython extension.
//!
//! Deliberately tiny. Both functions return plain data and never raise for scan problems: the Python layer
//! receives a report (possibly with an empty map) and decides what to log. No panic crosses into Python: each
//! function body runs under `catch_unwind` (a panic would otherwise surface as `PanicException`).

use std::ffi::OsString;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

use errata_core::{DiagnosticKind, PartialConfig, ScanReport, ScanRequest};
use pyo3::prelude::*;

/// Scan `root` and return the report as JSON: `{"map": …, "diagnostics": […], "stats": {…}}`.
///
/// `overrides` is a JSON object with kebab-case configuration keys. The GIL is released while scanning.
#[pyfunction]
#[pyo3(signature = (root, config_file=None, overrides=None))]
fn scan(py: Python<'_>, root: PathBuf, config_file: Option<PathBuf>, overrides: Option<String>) -> String {
    py.detach(move || {
        let run = move || {
            let overrides = match overrides.as_deref().map(serde_json::from_str::<PartialConfig>) {
                None => None,
                Some(Ok(patch)) => Some(patch),
                Some(Err(error)) => {
                    return ScanReport::failed(DiagnosticKind::Config, format!("invalid overrides: {error}")).to_json();
                }
            };
            errata_core::scan(&ScanRequest { root, config_file, overrides }).to_json()
        };
        catch_unwind(AssertUnwindSafe(run))
            .unwrap_or_else(|_| ScanReport::failed(DiagnosticKind::Panic, "internal panic").to_json())
    })
}

/// Run the command line interface with `args` (without the program name) and return its exit status (`0` if the
/// command itself panics).
#[pyfunction]
fn cli(py: Python<'_>, args: Vec<OsString>) -> u8 {
    py.detach(move || catch_unwind(AssertUnwindSafe(move || errata_cli::run(args))).unwrap_or(0))
}

#[pymodule(gil_used = false)]
fn _native(module: &Bound<'_, PyModule>) -> PyResult<()> {
    module.add("__version__", env!("CARGO_PKG_VERSION"))?;
    module.add("FORMAT_VERSION", errata_core::FORMAT_VERSION)?;
    module.add_function(wrap_pyfunction!(scan, module)?)?;
    module.add_function(wrap_pyfunction!(cli, module)?)?;
    Ok(())
}
