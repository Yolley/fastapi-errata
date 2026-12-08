//! Test helpers: scan inline Python sources written to a temporary directory.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use crate::config::PartialConfig;
use crate::model::{DiagnosticKind, ErrorEntry, ScanReport};
use crate::{ScanRequest, scan};

/// The result of scanning a small tree.
pub(crate) struct Scanned {
    pub(crate) report: ScanReport,
}

/// Write `files` (`path → source`) under a temporary root and scan it with `overrides`.
pub(crate) fn scan_files(files: &[(&str, &str)], overrides: PartialConfig) -> Scanned {
    let directory = tempfile::tempdir().unwrap();
    write_files(directory.path(), files);
    let request = ScanRequest {
        root: directory.path().to_path_buf(),
        config_file: None,
        overrides: Some(PartialConfig { timeout_ms: Some(0), ..overrides }),
    };
    Scanned { report: scan(&request) }
}

pub(crate) fn write_files(root: &Path, files: &[(&str, &str)]) {
    for (path, source) in files {
        let path = root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, source).unwrap();
    }
}

/// Scan with the default configuration.
pub(crate) fn scan_default(files: &[(&str, &str)]) -> Scanned {
    scan_files(files, PartialConfig::default())
}

/// The id the corpus format uses: the class name, or `"<status>:<detail>"` (`?` for a null detail).
pub(crate) fn error_id(entry: &ErrorEntry) -> String {
    match &entry.name {
        Some(name) => name.clone(),
        None => format!("{}:{}", entry.status, entry.detail.as_deref().unwrap_or("?")),
    }
}

impl Scanned {
    /// Errors of one function by id; empty when the function is not in the map.
    pub(crate) fn errors(&self, key: &str) -> BTreeSet<String> {
        let map = &self.report.map;
        map.functions
            .get(key)
            .map(|indices| indices.iter().map(|&index| error_id(&map.errors[index as usize])).collect())
            .unwrap_or_default()
    }

    /// Assert that `key` has exactly `expected`.
    #[track_caller]
    pub(crate) fn expect(&self, key: &str, expected: &[&str]) {
        let expected: BTreeSet<String> = expected.iter().map(|&id| id.to_owned()).collect();
        assert_eq!(self.errors(key), expected, "errors of {key}\nmap: {:#?}", self.functions());
    }

    pub(crate) fn functions(&self) -> BTreeMap<String, BTreeSet<String>> {
        self.report.map.functions.keys().map(|key| (key.clone(), self.errors(key))).collect()
    }

    pub(crate) fn entry(&self, id: &str) -> &ErrorEntry {
        self.report.map.errors.iter().find(|entry| error_id(entry) == id).unwrap_or_else(|| {
            panic!("no error {id} in {:#?}", self.report.map.errors);
        })
    }

    pub(crate) fn diagnostics(&self, kind: DiagnosticKind) -> usize {
        self.report.diagnostics.iter().filter(|diagnostic| diagnostic.kind == kind).count()
    }
}

/// The usual error module of the tests: a FastAPI base, a project base and a few errors.
pub(crate) const ERRORS: &str = r#"
from fastapi import HTTPException, status


class AppError(HTTPException):
    STATUS_CODE = status.HTTP_500_INTERNAL_SERVER_ERROR
    DETAIL = "Server error"

    def __init__(self, **kwargs):
        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL, **kwargs)


class NotFound(AppError):
    STATUS_CODE = status.HTTP_404_NOT_FOUND
    DETAIL = "Not found"


class ListingNotFound(NotFound):
    DETAIL = "Listing not found"


class BadRequest(AppError):
    STATUS_CODE = 400
    DETAIL = "Bad request"


class Conflict(AppError):
    STATUS_CODE = 409
    DETAIL = "Conflict"
"#;
