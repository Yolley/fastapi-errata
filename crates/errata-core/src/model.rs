//! The serialized output of a scan: format v1.
//!
//! This file is the contract between the scanner and every consumer (the Python layer, CI diffing, other tools).
//! Field names and meanings may only change together with [`FORMAT_VERSION`]. Additive, optional fields are allowed.

use std::collections::BTreeMap;

use serde::Serialize;

/// Bumped on any change a v1 reader could misread.
pub const FORMAT_VERSION: u32 = 1;

/// Hard cap on reported diagnostics, so a pathological tree cannot grow the report without bound.
pub const MAX_DIAGNOSTICS: usize = 256;

/// Function → errors map. This is exactly what `errata generate` writes to disk.
///
/// Deterministic for a given source tree and configuration: `errors` is sorted by
/// `(status, module, name, detail)` and `functions` is ordered by key, so the file is reproducible and diffable.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ErrorMap {
    /// Always [`FORMAT_VERSION`].
    pub version: u32,
    /// `"errata <crate version>"`.
    pub generator: String,
    /// Every distinct error some function can raise. Indexed by the values in `functions`.
    pub errors: Vec<ErrorEntry>,
    /// `"<module>:<qualname>"` → sorted, de-duplicated indices into `errors`.
    ///
    /// `qualname` is Python's `__qualname__` (`Class.method`, `outer.<locals>.inner`). Only functions with a
    /// non-empty set are present. Methods are listed once per class that exposes them, inherited ones included,
    /// so `type(obj).__qualname__ + ".method"` is always the right lookup key.
    pub functions: BTreeMap<String, Vec<u32>>,
}

/// One HTTP error: either an error class or an inline `HTTPException(status_code=…, detail=…)`.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct ErrorEntry {
    /// HTTP status code.
    pub status: u16,
    /// Module that defines the error class; `None` for an inline error.
    pub module: Option<String>,
    /// Qualified class name inside `module`; `None` for an inline error.
    pub name: Option<String>,
    /// Response `detail`; `None` when it is not a compile-time constant.
    pub detail: Option<String>,
    /// The constant class-level message of an error whose `detail` is `None` because it appends a runtime
    /// reason to that message. Absent from the JSON when there is none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail_hint: Option<String>,
    /// Machine-readable code, when the project has one (explicit attribute or derived from the class name).
    pub code: Option<String>,
    /// Project-defined ancestors, nearest first, each as `"<module>:<qualname>"`. Empty for an inline error.
    pub bases: Vec<String>,
}

/// Everything a scan produced. `map` is the product; the rest explains how the scan went.
#[derive(Debug, Clone, Default, Serialize)]
pub struct ScanReport {
    pub map: ErrorMap,
    /// Non-fatal problems, capped at [`MAX_DIAGNOSTICS`]. A scan never fails; it reports here instead.
    pub diagnostics: Vec<Diagnostic>,
    pub stats: Stats,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Diagnostic {
    pub kind: DiagnosticKind,
    /// Path relative to the project root, when the problem belongs to one file.
    pub path: Option<String>,
    /// 1-based line, when known.
    pub line: Option<u32>,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum DiagnosticKind {
    /// The configuration file was missing, unreadable or invalid; defaults were used for what could not be read.
    Config,
    /// A file or directory could not be read.
    Io,
    /// A file was skipped because it exceeds `max-file-size` or the nesting guard.
    Skipped,
    /// The parser reported syntax errors; whatever it recovered was still analysed.
    Syntax,
    /// Analysing one file panicked; that file contributes nothing.
    Panic,
    /// The time budget ran out; the map is empty.
    Timeout,
    /// A hard limit was exceeded (files, graph nodes, propagation memory); the map is empty.
    Limit,
    /// An error class or inline error whose status code is not a compile-time constant; it was left out.
    UnresolvedStatus,
    /// An ignore pattern or pragma that could not be parsed.
    Pattern,
    /// More diagnostics were produced than [`MAX_DIAGNOSTICS`]; this is the last entry.
    Truncated,
}

/// Counters and timings of one scan. Timings are wall-clock microseconds.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Stats {
    pub files: u32,
    pub files_skipped: u32,
    pub bytes: u64,
    pub threads: u32,
    pub functions: u32,
    pub classes: u32,
    pub error_classes: u32,
    pub raise_sites: u32,
    pub call_sites: u32,
    pub call_sites_resolved: u32,
    pub discover_us: u64,
    pub parse_us: u64,
    pub link_us: u64,
    pub propagate_us: u64,
    pub total_us: u64,
}

impl ErrorMap {
    /// An empty, valid map: what consumers get when nothing could be analysed.
    pub fn empty() -> Self {
        Self { version: FORMAT_VERSION, generator: generator(), errors: Vec::new(), functions: BTreeMap::new() }
    }

    /// Compact JSON, the on-disk format. Serialization of this type cannot fail; the fallback is an empty map.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self).unwrap_or_else(|_| EMPTY_MAP_JSON.to_owned())
    }
}

impl ScanReport {
    /// A report carrying an empty map and one diagnostic.
    pub fn failed(kind: DiagnosticKind, message: impl Into<String>) -> Self {
        Self {
            map: ErrorMap::empty(),
            diagnostics: vec![Diagnostic { kind, path: None, line: None, message: message.into() }],
            stats: Stats::default(),
        }
    }

    /// Compact JSON: `{"map": …, "diagnostics": […], "stats": {…}}`.
    pub fn to_json(&self) -> String {
        serde_json::to_string(self)
            .unwrap_or_else(|_| format!(r#"{{"map":{EMPTY_MAP_JSON},"diagnostics":[],"stats":{{}}}}"#))
    }
}

/// `"errata <crate version>"`.
pub fn generator() -> String {
    concat!("errata ", env!("CARGO_PKG_VERSION")).to_owned()
}

const EMPTY_MAP_JSON: &str = r#"{"version":1,"generator":"errata","errors":[],"functions":{}}"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_map_round_trips_as_v1() {
        let json = ErrorMap::empty().to_json();
        let value: serde_json::Value = serde_json::from_str(&json).unwrap();
        assert_eq!(value["version"], 1);
        assert_eq!(value["errors"].as_array().unwrap().len(), 0);
        assert_eq!(value["functions"].as_object().unwrap().len(), 0);
    }

    #[test]
    fn fallback_literal_is_valid_json() {
        let value: serde_json::Value = serde_json::from_str(EMPTY_MAP_JSON).unwrap();
        assert_eq!(value["version"], FORMAT_VERSION);
    }

    #[test]
    fn diagnostic_kinds_serialize_kebab_case() {
        let json = serde_json::to_string(&DiagnosticKind::UnresolvedStatus).unwrap();
        assert_eq!(json, r#""unresolved-status""#);
    }
}
