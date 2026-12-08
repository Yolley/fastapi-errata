//! Analysis corpus: every directory under `tests/corpus/` (repository root) with an `expected.json` is a scan root.
//!
//! ```json
//! {
//!   "description": "…",
//!   "errors": {"NotFound": {"status": 404, "detail": "Requested resource not found", "code": null}},
//!   "functions": {"pkg.mod:func": ["NotFound", "400:Invalid input", "400:?"]},
//!   "absent": ["pkg.mod:helper"]
//! }
//! ```
//!
//! An error id is the class name (`module:name` when the bare name is ambiguous in the case) or, for an inline
//! error, `"<status>:<detail>"` with `?` for a null detail. `functions` lists exact sets (`[]` means absent),
//! `absent` keys must not be in the map, `errors` checks only the fields it lists. Cases are discovered when the
//! test runs; every mismatch of every case is reported in one failure.

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use errata_core::model::ErrorEntry;
use errata_core::{ScanReport, ScanRequest, scan};
use serde_json::Value;

fn corpus_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus")
}

fn cases() -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(corpus_root()) else { return Vec::new() };
    let mut cases: Vec<PathBuf> =
        entries.flatten().map(|entry| entry.path()).filter(|path| path.join("expected.json").is_file()).collect();
    cases.sort();
    cases
}

/// Ids of every error entry: the bare name when unique in the map, `module:name` otherwise.
fn error_ids(errors: &[ErrorEntry]) -> Vec<String> {
    let mut counts: BTreeMap<&str, usize> = BTreeMap::new();
    for entry in errors {
        if let Some(name) = &entry.name {
            *counts.entry(name.as_str()).or_default() += 1;
        }
    }
    errors
        .iter()
        .map(|entry| match (&entry.name, &entry.module) {
            (Some(name), Some(module)) if counts.get(name.as_str()).copied().unwrap_or(0) > 1 => {
                format!("{module}:{name}")
            }
            (Some(name), _) => name.clone(),
            (None, _) => format!("{}:{}", entry.status, entry.detail.as_deref().unwrap_or("?")),
        })
        .collect()
}

fn actual_set(report: &ScanReport, ids: &[String], key: &str) -> BTreeSet<String> {
    report
        .map
        .functions
        .get(key)
        .map(|indices| indices.iter().filter_map(|&index| ids.get(index as usize).cloned()).collect())
        .unwrap_or_default()
}

/// Also accept `module:name` for an id the map can name unambiguously.
fn find_entry<'a>(report: &'a ScanReport, ids: &[String], id: &str) -> Option<&'a ErrorEntry> {
    let errors = &report.map.errors;
    if let Some(index) = ids.iter().position(|candidate| candidate == id) {
        return errors.get(index);
    }
    let (module, name) = id.split_once(':')?;
    errors.iter().find(|entry| entry.module.as_deref() == Some(module) && entry.name.as_deref() == Some(name))
}

fn normalise(expected: &BTreeSet<String>, report: &ScanReport, ids: &[String]) -> BTreeSet<String> {
    expected
        .iter()
        .map(|id| {
            // `module:Name` where the bare name is unique: compare as the bare name.
            find_entry(report, ids, id)
                .and_then(|entry| report.map.errors.iter().position(|candidate| candidate == entry))
                .and_then(|index| ids.get(index).cloned())
                .unwrap_or_else(|| id.clone())
        })
        .collect()
}

fn field_value(entry: &ErrorEntry, field: &str) -> Option<Value> {
    let value = serde_json::to_value(entry).ok()?;
    value.get(field).cloned()
}

fn check_case(case: &Path) -> Vec<String> {
    let mut problems = Vec::new();
    let text = match fs::read_to_string(case.join("expected.json")) {
        Ok(text) => text,
        Err(error) => return vec![format!("cannot read expected.json: {error}")],
    };
    let expected: Value = match serde_json::from_str(&text) {
        Ok(value) => value,
        Err(error) => return vec![format!("invalid expected.json: {error}")],
    };
    let report = scan(&ScanRequest { root: case.to_path_buf(), ..ScanRequest::default() });
    let ids = error_ids(&report.map.errors);

    if let Some(functions) = expected.get("functions").and_then(Value::as_object) {
        for (key, list) in functions {
            let wanted: BTreeSet<String> =
                list.as_array().into_iter().flatten().filter_map(|id| id.as_str().map(str::to_owned)).collect();
            let wanted = normalise(&wanted, &report, &ids);
            let actual = actual_set(&report, &ids, key);
            if wanted != actual {
                let missing: Vec<_> = wanted.difference(&actual).collect();
                let extra: Vec<_> = actual.difference(&wanted).collect();
                problems.push(format!("{key}: missing {missing:?}, unexpected {extra:?}"));
            }
        }
    }
    if let Some(absent) = expected.get("absent").and_then(Value::as_array) {
        for key in absent.iter().filter_map(Value::as_str) {
            if report.map.functions.contains_key(key) {
                problems.push(format!("{key}: should be absent, has {:?}", actual_set(&report, &ids, key)));
            }
        }
    }
    if let Some(errors) = expected.get("errors").and_then(Value::as_object) {
        for (id, fields) in errors {
            let Some(entry) = find_entry(&report, &ids, id) else {
                problems.push(format!("error {id}: not in the map (errors: {ids:?})"));
                continue;
            };
            for (field, wanted) in fields.as_object().into_iter().flatten() {
                let actual = field_value(entry, field).unwrap_or(Value::Null);
                if &actual != wanted {
                    problems.push(format!("error {id}: {field} is {actual}, expected {wanted}"));
                }
            }
        }
    }
    if !problems.is_empty() && !report.diagnostics.is_empty() {
        let diagnostics: Vec<String> = report
            .diagnostics
            .iter()
            .map(|item| {
                format!(
                    "{:?} {}:{} {}",
                    item.kind,
                    item.path.as_deref().unwrap_or("-"),
                    item.line.unwrap_or(0),
                    item.message
                )
            })
            .collect();
        problems.push(format!("(diagnostics: {diagnostics:#?})"));
    }
    problems
}

#[test]
fn corpus() {
    let cases = cases();
    let mut failures = String::new();
    let mut failed = 0;
    for case in &cases {
        let problems = check_case(case);
        if problems.is_empty() {
            continue;
        }
        failed += 1;
        let name = case.file_name().map(|name| name.to_string_lossy().into_owned()).unwrap_or_default();
        let _ = writeln!(failures, "\n== {name}");
        for problem in problems {
            let _ = writeln!(failures, "   {problem}");
        }
    }
    assert!(failed == 0, "{failed} of {} corpus cases failed:{failures}", cases.len());
}
