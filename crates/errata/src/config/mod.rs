//! Scanner configuration.
//!
//! Read from `[tool.errata]` in `pyproject.toml` or from the top level of `errata.toml` (which wins when both
//! exist), then overlaid with a [`PartialConfig`] from the caller (CLI flags, Python keyword arguments).
//! Keys are kebab-case. A missing or broken file is never an error: defaults apply and a diagnostic is reported.

pub(crate) mod file;

use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::model::Diagnostic;

/// Default per-file size cap: generated or vendored megafiles are skipped rather than parsed.
pub const DEFAULT_MAX_FILE_SIZE: u64 = 1024 * 1024;
/// Default wall-clock budget for a whole scan.
pub const DEFAULT_TIMEOUT_MS: u64 = 10_000;
/// Default cap on discovered files: a scan pointed at the wrong directory stops instead of walking a disk.
pub const DEFAULT_MAX_FILES: u32 = 100_000;
/// Default relative path of the pre-generated map.
pub const DEFAULT_OUTPUT: &str = "errata.json";

/// How an error's machine-readable `code` is produced when the class has no explicit code attribute.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CodeStyle {
    /// No code: the error body is `{"detail": …}`.
    #[default]
    None,
    /// `ListingNotFound` → `LISTING_NOT_FOUND`, byte-for-byte what `humps.decamelize(name).upper()` returns.
    ScreamingSnake,
}

/// Fully resolved configuration. See `docs/architecture.md` for the meaning of every key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Directory that contains the top-level packages, relative to the project root. Module names start here.
    pub src: PathBuf,
    /// Files or directories to scan, relative to `src`.
    pub include: Vec<String>,
    /// Paths to leave out: an entry with a `/` is a prefix relative to `src`, one without is a name at any depth.
    pub exclude: Vec<String>,
    /// Dotted paths of the exception types whose subclasses are HTTP errors.
    pub base_classes: Vec<String>,
    /// Class attributes that may hold the status code, in priority order.
    pub status_attrs: Vec<String>,
    /// Class attributes that may hold the detail message, in priority order.
    pub detail_attrs: Vec<String>,
    /// Class attributes that may hold an explicit code, in priority order.
    pub code_attrs: Vec<String>,
    pub code_style: CodeStyle,
    /// Error patterns left out of every function's set. Grammar in `docs/architecture.md`.
    pub ignore: Vec<String>,
    /// Dotted paths of callables that invoke their first argument (`asyncio.to_thread(fn, …)`).
    pub call_through: Vec<String>,
    /// Dotted paths of decorators that catch and swallow exceptions around the function they wrap.
    pub swallowing_decorators: Vec<String>,
    /// Where `errata generate` writes the map, relative to the project root.
    pub output: PathBuf,
    /// Worker threads; `0` picks `min(available cores, 8)`.
    pub threads: u32,
    /// Files larger than this many bytes are skipped.
    pub max_file_size: u64,
    /// A scan that discovers more files than this stops with a `limit` diagnostic; `0` disables the cap.
    pub max_files: u32,
    /// The scan stops with an empty map when this many milliseconds have passed; `0` disables the budget.
    pub timeout_ms: u64,
}

/// Every key optional: the shape of the TOML table and of caller overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "kebab-case", default)]
pub struct PartialConfig {
    pub src: Option<PathBuf>,
    pub include: Option<Vec<String>>,
    pub exclude: Option<Vec<String>>,
    pub base_classes: Option<Vec<String>>,
    pub status_attrs: Option<Vec<String>>,
    pub detail_attrs: Option<Vec<String>>,
    pub code_attrs: Option<Vec<String>>,
    pub code_style: Option<CodeStyle>,
    pub ignore: Option<Vec<String>>,
    pub call_through: Option<Vec<String>>,
    pub swallowing_decorators: Option<Vec<String>>,
    pub output: Option<PathBuf>,
    pub threads: Option<u32>,
    pub max_file_size: Option<u64>,
    pub max_files: Option<u32>,
    pub timeout_ms: Option<u64>,
}

impl Default for Config {
    fn default() -> Self {
        let strings = |items: &[&str]| items.iter().map(|&item| item.to_owned()).collect::<Vec<_>>();
        Self {
            src: PathBuf::from("."),
            include: strings(&["."]),
            exclude: strings(&[
                "__pycache__",
                ".venv",
                "venv",
                ".git",
                "node_modules",
                "site-packages",
                "migrations",
                "tests",
            ]),
            base_classes: strings(&[
                "fastapi.HTTPException",
                "fastapi.exceptions.HTTPException",
                "starlette.exceptions.HTTPException",
            ]),
            status_attrs: strings(&["STATUS_CODE", "status_code"]),
            detail_attrs: strings(&["DETAIL", "detail"]),
            code_attrs: strings(&["CODE", "code"]),
            code_style: CodeStyle::None,
            ignore: Vec::new(),
            call_through: strings(&[
                "asyncio.to_thread",
                "anyio.to_thread.run_sync",
                "starlette.concurrency.run_in_threadpool",
                "fastapi.concurrency.run_in_threadpool",
            ]),
            swallowing_decorators: Vec::new(),
            output: PathBuf::from(DEFAULT_OUTPUT),
            threads: 0,
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_files: DEFAULT_MAX_FILES,
            timeout_ms: DEFAULT_TIMEOUT_MS,
        }
    }
}

impl Config {
    /// Overlay every key that `patch` sets.
    pub fn apply(&mut self, patch: PartialConfig) {
        macro_rules! overlay {
            ($($field:ident),* $(,)?) => {
                $(if let Some(value) = patch.$field { self.$field = value; })*
            };
        }
        overlay!(
            src,
            include,
            exclude,
            base_classes,
            status_attrs,
            detail_attrs,
            code_attrs,
            code_style,
            ignore,
            call_through,
            swallowing_decorators,
            output,
            threads,
            max_file_size,
            max_files,
            timeout_ms,
        );
    }

    /// Resolve the configuration for `root`.
    ///
    /// Order: defaults, then `config_file` (or, when `None`, `root/errata.toml`, else `[tool.errata]` in
    /// `root/pyproject.toml`), then `overrides`. Problems are pushed to `diagnostics`; this never fails.
    pub fn resolve(
        root: &Path,
        config_file: Option<&Path>,
        overrides: Option<PartialConfig>,
        diagnostics: &mut Vec<Diagnostic>,
    ) -> Self {
        let mut config = Self::default();
        if let Some(patch) = crate::config::file::load(root, config_file, diagnostics) {
            config.apply(patch);
        }
        if let Some(patch) = overrides {
            config.apply(patch);
        }
        config
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overlay_replaces_only_what_is_set() {
        let mut config = Config::default();
        let patch = PartialConfig {
            include: Some(vec!["app".to_owned()]),
            code_style: Some(CodeStyle::ScreamingSnake),
            ..PartialConfig::default()
        };
        config.apply(patch);
        assert_eq!(config.include, ["app"]);
        assert_eq!(config.code_style, CodeStyle::ScreamingSnake);
        assert_eq!(config.max_file_size, DEFAULT_MAX_FILE_SIZE);
    }

    #[test]
    fn partial_config_reads_kebab_case_json() {
        let patch: PartialConfig =
            serde_json::from_str(r#"{"code-style":"screaming-snake","max-file-size":10,"base-classes":["a.B"]}"#)
                .unwrap();
        assert_eq!(patch.code_style, Some(CodeStyle::ScreamingSnake));
        assert_eq!(patch.max_file_size, Some(10));
        assert_eq!(patch.base_classes.as_deref(), Some(&["a.B".to_owned()][..]));
    }
}
