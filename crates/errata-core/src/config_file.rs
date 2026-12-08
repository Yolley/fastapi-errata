//! Locating and reading the configuration file.
//!
//! A broken file never fails the scan: unreadable or unparseable files are reported and ignored, unknown keys are
//! reported, and a key with a value of the wrong type is reported while every other key still applies.

use std::fs;
use std::path::Path;
#[cfg(test)]
use std::path::PathBuf;

use crate::config::PartialConfig;
use crate::model::{Diagnostic, DiagnosticKind};

const KNOWN_KEYS: &[&str] = &[
    "src",
    "include",
    "exclude",
    "base-classes",
    "status-attrs",
    "detail-attrs",
    "code-attrs",
    "code-style",
    "ignore",
    "call-through",
    "swallowing-decorators",
    "output",
    "threads",
    "max-file-size",
    "max-files",
    "timeout-ms",
];

/// Read the configuration table for `root`.
///
/// With `config_file` set, only that file is read: `pyproject.toml`-style files contribute `[tool.errata]`, any
/// other file its top level. Otherwise `root/errata.toml` is tried, then `[tool.errata]` in `root/pyproject.toml`.
/// Returns `None` when no table exists; unreadable or invalid input adds a `Config` diagnostic and returns `None`.
pub(crate) fn load(
    root: &Path,
    config_file: Option<&Path>,
    diagnostics: &mut Vec<Diagnostic>,
) -> Option<PartialConfig> {
    let path = if let Some(path) = config_file {
        let candidate = if path.is_relative() && !path.exists() { root.join(path) } else { path.to_path_buf() };
        if !candidate.is_file() {
            report(diagnostics, &candidate, "configuration file not found; using defaults".to_owned());
            return None;
        }
        candidate
    } else {
        let errata = root.join("errata.toml");
        let pyproject = root.join("pyproject.toml");
        if errata.is_file() {
            errata
        } else if pyproject.is_file() {
            pyproject
        } else {
            return None;
        }
    };
    let text = match fs::read_to_string(&path) {
        Ok(text) => text,
        Err(error) => {
            report(diagnostics, &path, format!("cannot read configuration: {error}"));
            return None;
        }
    };
    let document: toml::Table = match toml::from_str(&text) {
        Ok(document) => document,
        Err(error) => {
            report(diagnostics, &path, format!("invalid TOML: {}", error.message()));
            return None;
        }
    };
    let is_pyproject = path.file_name().is_some_and(|name| name == "pyproject.toml");
    let table = if is_pyproject {
        match document.get("tool").and_then(|tool| tool.get("errata")) {
            Some(toml::Value::Table(table)) => table.clone(),
            Some(_) => {
                report(diagnostics, &path, "[tool.errata] is not a table".to_owned());
                return None;
            }
            None => return None,
        }
    } else {
        document
    };
    Some(parse_table(&table, &path, diagnostics))
}

fn report(diagnostics: &mut Vec<Diagnostic>, path: &Path, message: String) {
    diagnostics.push(Diagnostic {
        kind: DiagnosticKind::Config,
        path: Some(path.display().to_string()),
        line: None,
        message,
    });
}

/// Deserialize key by key so one bad value does not discard the others.
fn parse_table(table: &toml::Table, path: &Path, diagnostics: &mut Vec<Diagnostic>) -> PartialConfig {
    let mut merged = PartialConfig::default();
    for (key, value) in table {
        if !KNOWN_KEYS.contains(&key.as_str()) {
            report(diagnostics, path, format!("unknown configuration key `{key}`"));
            continue;
        }
        let mut one_key = toml::Table::new();
        one_key.insert(key.clone(), value.clone());
        match one_key.try_into::<PartialConfig>() {
            Ok(parsed) => merge(&mut merged, parsed),
            Err(error) => report(diagnostics, path, format!("invalid value for `{key}`: {}", error.message())),
        }
    }
    merged
}

fn merge(into: &mut PartialConfig, patch: PartialConfig) {
    macro_rules! take {
        ($($field:ident),* $(,)?) => {
            $(if patch.$field.is_some() { into.$field = patch.$field; })*
        };
    }
    take!(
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

/// Exposed for tests: the path `load` would read without an explicit file.
#[cfg(test)]
fn discovered_path(root: &Path) -> Option<PathBuf> {
    [root.join("errata.toml"), root.join("pyproject.toml")].into_iter().find(|path| path.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::{CodeStyle, Config};

    fn write(root: &Path, name: &str, text: &str) -> PathBuf {
        let path = root.join(name);
        fs::write(&path, text).unwrap();
        path
    }

    #[test]
    fn no_file_means_no_table() {
        let directory = tempfile::tempdir().unwrap();
        let mut diagnostics = Vec::new();
        assert_eq!(load(directory.path(), None, &mut diagnostics), None);
        assert_eq!(diagnostics, []);
        assert_eq!(discovered_path(directory.path()), None);
    }

    #[test]
    fn errata_toml_wins_over_pyproject() {
        let directory = tempfile::tempdir().unwrap();
        write(directory.path(), "pyproject.toml", "[tool.errata]\ninclude = [\"py\"]\n");
        write(directory.path(), "errata.toml", "include = [\"app\"]\ncode-style = \"screaming-snake\"\n");
        let mut diagnostics = Vec::new();
        let patch = load(directory.path(), None, &mut diagnostics).unwrap();
        assert_eq!(patch.include.as_deref(), Some(&["app".to_owned()][..]));
        assert_eq!(patch.code_style, Some(CodeStyle::ScreamingSnake));
        assert_eq!(diagnostics, []);
    }

    #[test]
    fn pyproject_tool_table() {
        let directory = tempfile::tempdir().unwrap();
        write(directory.path(), "pyproject.toml", "[project]\nname = \"x\"\n[tool.errata]\nthreads = 2\n");
        let mut diagnostics = Vec::new();
        let patch = load(directory.path(), None, &mut diagnostics).unwrap();
        assert_eq!(patch.threads, Some(2));
        let mut config = Config::default();
        config.apply(patch);
        assert_eq!(config.threads, 2);
        // Without the table there is nothing to apply.
        write(directory.path(), "pyproject.toml", "[project]\nname = \"x\"\n");
        assert_eq!(load(directory.path(), None, &mut diagnostics), None);
    }

    #[test]
    fn explicit_file_and_errors() {
        let directory = tempfile::tempdir().unwrap();
        let custom = write(directory.path(), "custom.toml", "timeout-ms = \"soon\"\nmax-file-size = 10\nbogus = 1\n");
        let mut diagnostics = Vec::new();
        let patch = load(directory.path(), Some(&custom), &mut diagnostics).unwrap();
        assert_eq!(patch.max_file_size, Some(10));
        assert_eq!(patch.timeout_ms, None);
        assert_eq!(diagnostics.len(), 2, "{diagnostics:?}");
        assert!(diagnostics.iter().all(|diagnostic| diagnostic.kind == DiagnosticKind::Config));

        let mut diagnostics = Vec::new();
        assert_eq!(load(directory.path(), Some(Path::new("missing.toml")), &mut diagnostics), None);
        assert_eq!(diagnostics.len(), 1);

        let broken = write(directory.path(), "broken.toml", "include = [");
        let mut diagnostics = Vec::new();
        assert_eq!(load(directory.path(), Some(&broken), &mut diagnostics), None);
        assert_eq!(diagnostics.len(), 1);

        // A relative explicit path resolves against the root when it does not exist as given.
        let mut diagnostics = Vec::new();
        assert!(load(directory.path(), Some(Path::new("custom.toml")), &mut diagnostics).is_some());
    }
}
