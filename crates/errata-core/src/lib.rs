//! errata-core: which HTTP errors can each Python function raise?
//!
//! The crate parses a Python source tree, builds a call graph and propagates raised HTTP errors along it.
//! The result is an [`ErrorMap`]: `"<module>:<qualname>"` → errors. `docs/architecture.md` specifies the analysis.
//!
//! # Never-fail contract
//!
//! [`scan`] does not return a `Result` and does not panic. Unreadable files, syntax errors, an exhausted time
//! budget and internal panics all degrade to a smaller (possibly empty) map plus [`Diagnostic`]s. Callers embed
//! this in application start-up, where documentation must never block the launch.

mod casing;
mod classes;
pub mod config;
mod config_file;
mod discover;
mod emit;
pub mod explain;
mod extract;
mod facts;
mod graph;
mod guard;
mod intern;
mod link;
pub mod model;
mod patterns;
mod pipeline;
mod pragma;
mod propagate;
mod resolve;
mod status;
#[cfg(test)]
mod testing;

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;

pub use config::{CodeStyle, Config, PartialConfig};
pub use model::{Diagnostic, DiagnosticKind, ErrorEntry, ErrorMap, FORMAT_VERSION, ScanReport, Stats};

/// What to scan and how.
#[derive(Debug, Clone, Default)]
pub struct ScanRequest {
    /// Project root: where `pyproject.toml` lives and what relative configuration paths resolve against.
    pub root: PathBuf,
    /// Explicit configuration file; `None` discovers `errata.toml` / `pyproject.toml` in `root`.
    pub config_file: Option<PathBuf>,
    /// Caller overrides, applied on top of the file.
    pub overrides: Option<PartialConfig>,
}

/// Scan a project. Infallible by contract: see the crate documentation.
pub fn scan(request: &ScanRequest) -> ScanReport {
    match catch_unwind(AssertUnwindSafe(|| scan_inner(request))) {
        Ok(report) => report,
        Err(payload) => ScanReport::failed(DiagnosticKind::Panic, panic_message(payload.as_ref())),
    }
}

/// Explain why `query.function` has its errors: one call chain to a raise site per error (see [`explain`]).
///
/// Re-runs the scan with provenance enabled; a normal [`scan`] keeps none and pays nothing for this. Infallible
/// like [`scan`]: problems are in the returned report.
pub fn why(request: &ScanRequest, query: &explain::Query) -> (explain::Explanation, ScanReport) {
    let run = || {
        let mut diagnostics = Vec::new();
        let config =
            Config::resolve(&request.root, request.config_file.as_deref(), request.overrides.clone(), &mut diagnostics);
        pipeline::analyse(&request.root, &config, diagnostics, Some(query))
    };
    match catch_unwind(AssertUnwindSafe(run)) {
        Ok((report, explanation)) => (explanation.unwrap_or_default(), report),
        Err(payload) => (
            explain::Explanation::default(),
            ScanReport::failed(DiagnosticKind::Panic, panic_message(payload.as_ref())),
        ),
    }
}

/// Resolve the configuration a scan of `request` would use, with the diagnostics that resolution produced.
pub fn resolve_config(request: &ScanRequest) -> (Config, Vec<Diagnostic>) {
    let mut diagnostics = Vec::new();
    let resolved = catch_unwind(AssertUnwindSafe(|| {
        let mut local = Vec::new();
        let config =
            Config::resolve(&request.root, request.config_file.as_deref(), request.overrides.clone(), &mut local);
        (config, local)
    }));
    match resolved {
        Ok((config, local)) => {
            diagnostics.extend(local);
            (config, diagnostics)
        }
        Err(payload) => {
            diagnostics.push(Diagnostic {
                kind: DiagnosticKind::Panic,
                path: None,
                line: None,
                message: panic_message(payload.as_ref()),
            });
            (Config::default(), diagnostics)
        }
    }
}

fn scan_inner(request: &ScanRequest) -> ScanReport {
    let mut diagnostics = Vec::new();
    let config =
        Config::resolve(&request.root, request.config_file.as_deref(), request.overrides.clone(), &mut diagnostics);
    pipeline::run(&request.root, &config, diagnostics)
}

/// Best-effort text of a panic payload.
pub(crate) fn panic_message(payload: &(dyn std::any::Any + Send)) -> String {
    if let Some(text) = payload.downcast_ref::<&'static str>() {
        format!("internal panic: {text}")
    } else if let Some(text) = payload.downcast_ref::<String>() {
        format!("internal panic: {text}")
    } else {
        "internal panic".to_owned()
    }
}
