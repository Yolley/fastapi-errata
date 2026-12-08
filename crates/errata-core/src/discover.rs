//! Module discovery (spec 4.1): every `*.py` under the `include` paths, minus `exclude`, without following
//! symlinks, named by its path relative to `src`.

use std::fs;
use std::path::{Path, PathBuf};

use crate::config::Config;
use crate::model::DiagnosticKind;
use crate::pipeline::{Budget, Diagnostics, Stop};

#[derive(Debug, Clone)]
pub(crate) struct SourceFile {
    pub(crate) path: PathBuf,
    /// Path relative to the project root, `/`-separated: what diagnostics show.
    pub(crate) display: String,
    pub(crate) module: String,
    pub(crate) is_package: bool,
}

/// Result of discovery: the files to analyse (sorted, unique) and how many were skipped.
///
/// File sizes are not looked up here (one `lstat` per file is most of discovery's cost): the workers read at
/// most `max-file-size + 1` bytes of a file and skip it when it is larger.
#[derive(Debug, Default)]
pub(crate) struct Discovered {
    pub(crate) files: Vec<SourceFile>,
    pub(crate) skipped: u32,
}

enum Exclude {
    /// A file or directory name matched at any depth.
    Name(String),
    /// A path prefix relative to `src`, as components.
    Prefix(Vec<String>),
}

impl Exclude {
    fn parse(text: &str) -> Option<Self> {
        let components: Vec<String> =
            text.split('/').filter(|part| !part.is_empty() && *part != ".").map(str::to_owned).collect();
        if !text.contains('/') {
            return components.into_iter().next().map(Exclude::Name);
        }
        (!components.is_empty()).then_some(Exclude::Prefix(components))
    }

    fn matches(&self, components: &[String]) -> bool {
        match self {
            Exclude::Name(name) => components.iter().any(|component| component == name),
            Exclude::Prefix(prefix) => components.starts_with(prefix),
        }
    }
}

/// Discover the files to scan. Stops with [`Stop::Limit`] when more than `max-files` files are found (`0`: no
/// cap) and with [`Stop::Timeout`] when the budget runs out during the walk.
pub(crate) fn discover(
    root: &Path,
    config: &Config,
    diagnostics: &mut Diagnostics,
    budget: &Budget,
) -> Result<Discovered, Stop> {
    let mut discovered = Discovered::default();
    if !root.is_dir() {
        diagnostics.push(DiagnosticKind::Io, None, None, format!("project root {} is not a directory", root.display()));
        return Ok(discovered);
    }
    let limit = Limit { max_files: config.max_files as usize, budget };
    let src = root.join(&config.src);
    let excludes: Vec<Exclude> = config.exclude.iter().filter_map(|text| Exclude::parse(text)).collect();
    let display_prefix = display_path(&config.src);

    let mut candidates: Vec<(Vec<String>, PathBuf)> = Vec::new();
    for include in &config.include {
        let components: Vec<String> =
            include.split('/').filter(|part| !part.is_empty() && *part != ".").map(str::to_owned).collect();
        if components.iter().any(|component| component == "..") {
            diagnostics.push(DiagnosticKind::Config, None, None, format!("include path {include} leaves `src`"));
            continue;
        }
        let path = components.iter().fold(src.clone(), |path, component| path.join(component));
        let Ok(metadata) = fs::symlink_metadata(&path) else {
            diagnostics.push(DiagnosticKind::Io, None, None, format!("include path {include} does not exist"));
            continue;
        };
        if excludes.iter().any(|exclude| exclude.matches(&components)) {
            continue;
        }
        if metadata.is_dir() {
            walk(&path, components, &excludes, &mut candidates, diagnostics, &display_prefix, &limit)?;
        } else if metadata.is_file() && path.extension().is_some_and(|extension| extension == "py") {
            candidates.push((components, path));
            limit.check(candidates.len())?;
        }
    }

    candidates.sort_by(|left, right| left.0.cmp(&right.0));
    candidates.dedup_by(|left, right| left.0 == right.0);

    let mut files: Vec<SourceFile> = Vec::with_capacity(candidates.len());
    for (components, path) in candidates {
        let display = join_display(&display_prefix, &components);
        let Some((module, is_package)) = module_name(&components) else {
            continue;
        };
        files.push(SourceFile { path, display, module, is_package });
    }

    // `pkg.py` and `pkg/__init__.py` name the same module; Python imports the package.
    files.sort_by(|left, right| left.module.cmp(&right.module).then(right.is_package.cmp(&left.is_package)));
    let mut unique: Vec<SourceFile> = Vec::with_capacity(files.len());
    for file in files {
        if unique.last().is_some_and(|previous: &SourceFile| previous.module == file.module) {
            discovered.skipped += 1;
            diagnostics.push(
                DiagnosticKind::Skipped,
                Some(file.display.clone()),
                None,
                format!("module {} is already defined by another file", file.module),
            );
            continue;
        }
        unique.push(file);
    }
    unique.sort_by(|left, right| left.display.cmp(&right.display));
    discovered.files = unique;
    Ok(discovered)
}

/// What stops a walk: the file cap and the time budget.
struct Limit<'b> {
    max_files: usize,
    budget: &'b Budget,
}

impl Limit<'_> {
    fn check(&self, files: usize) -> Result<(), Stop> {
        if self.max_files > 0 && files > self.max_files {
            return Err(Stop::Limit(format!("more than max-files ({}) Python files were found", self.max_files)));
        }
        if self.budget.expired() {
            return Err(Stop::Timeout);
        }
        Ok(())
    }
}

fn walk(
    directory: &Path,
    components: Vec<String>,
    excludes: &[Exclude],
    candidates: &mut Vec<(Vec<String>, PathBuf)>,
    diagnostics: &mut Diagnostics,
    display_prefix: &str,
    limit: &Limit<'_>,
) -> Result<(), Stop> {
    let mut stack = vec![(directory.to_path_buf(), components)];
    while let Some((directory, components)) = stack.pop() {
        limit.check(candidates.len())?;
        let entries = match fs::read_dir(&directory) {
            Ok(entries) => entries,
            Err(error) => {
                diagnostics.push(
                    DiagnosticKind::Io,
                    Some(join_display(display_prefix, &components)),
                    None,
                    format!("cannot list directory: {error}"),
                );
                continue;
            }
        };
        for entry in entries.flatten() {
            limit.check(candidates.len())?;
            let Ok(file_type) = entry.file_type() else { continue };
            if file_type.is_symlink() {
                continue;
            }
            let Ok(name) = entry.file_name().into_string() else { continue };
            let mut child = components.clone();
            child.push(name);
            if excludes.iter().any(|exclude| exclude.matches(&child)) {
                continue;
            }
            if file_type.is_dir() {
                stack.push((entry.path(), child));
            } else if file_type.is_file()
                && Path::new(&child[child.len() - 1]).extension().is_some_and(|extension| extension == "py")
            {
                candidates.push((child, entry.path()));
                limit.check(candidates.len())?;
            }
        }
    }
    Ok(())
}

/// `a/b/c.py` → `a.b.c`; `a/b/__init__.py` → `a.b` (a package).
fn module_name(components: &[String]) -> Option<(String, bool)> {
    let (last, parents) = components.split_last()?;
    let stem = last.strip_suffix(".py")?;
    let is_package = stem == "__init__";
    let mut parts: Vec<&str> = parents.iter().map(String::as_str).collect();
    if !is_package {
        parts.push(stem);
    }
    if parts.is_empty() || parts.iter().any(|part| part.is_empty() || part.contains('.')) {
        return None;
    }
    Some((parts.join("."), is_package))
}

fn display_path(path: &Path) -> String {
    let text = path.to_string_lossy().replace('\\', "/");
    let trimmed = text.trim_start_matches("./").trim_end_matches('/');
    if trimmed == "." { String::new() } else { trimmed.to_owned() }
}

fn join_display(prefix: &str, components: &[String]) -> String {
    let mut text = String::from(prefix);
    for component in components {
        if !text.is_empty() {
            text.push('/');
        }
        text.push_str(component);
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    fn touch(root: &Path, relative: &str, contents: &str) {
        let path = root.join(relative);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, contents).unwrap();
    }

    fn modules(root: &Path, config: &Config) -> (Vec<String>, Diagnostics) {
        let mut diagnostics = Diagnostics::default();
        let discovered = discover(root, config, &mut diagnostics, &Budget::unlimited()).unwrap();
        (discovered.files.into_iter().map(|file| file.module).collect(), diagnostics)
    }

    #[test]
    fn names_modules_and_packages() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        touch(root, "app/__init__.py", "");
        touch(root, "app/api.py", "");
        touch(root, "app/sub/mod.py", "");
        touch(root, "app/notes.txt", "");
        touch(root, "app/tests/test_x.py", "");
        touch(root, "app/__pycache__/x.py", "");
        touch(root, "app/legacy/old.py", "");
        touch(root, "other/x.py", "");
        let config = Config {
            include: vec!["app".into()],
            exclude: vec!["tests".into(), "__pycache__".into(), "app/legacy".into()],
            ..Config::default()
        };
        let (names, _) = modules(root, &config);
        assert_eq!(names, ["app", "app.api", "app.sub.mod"]);
    }

    #[test]
    fn src_changes_module_names() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        touch(root, "src/pkg/a.py", "");
        let config = Config { src: "src".into(), ..Config::default() };
        let mut diagnostics = Diagnostics::default();
        let discovered = discover(root, &config, &mut diagnostics, &Budget::unlimited()).unwrap();
        assert_eq!(discovered.files[0].module, "pkg.a");
        assert_eq!(discovered.files[0].display, "src/pkg/a.py");
    }

    #[test]
    fn package_wins_over_module_of_the_same_name() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        touch(root, "pkg.py", "");
        touch(root, "pkg/__init__.py", "");
        let (names, diagnostics) = modules(root, &Config::default());
        assert_eq!(names, ["pkg"]);
        assert_eq!(diagnostics.items().len(), 1);
    }

    #[test]
    fn missing_root_and_include_are_reported() {
        let directory = tempfile::tempdir().unwrap();
        let (names, diagnostics) = modules(&directory.path().join("missing"), &Config::default());
        assert_eq!(names, Vec::<String>::new());
        assert_eq!(diagnostics.items()[0].kind, DiagnosticKind::Io);
        let config = Config { include: vec!["nope".into()], ..Config::default() };
        let (_, diagnostics) = modules(directory.path(), &config);
        assert_eq!(diagnostics.items()[0].kind, DiagnosticKind::Io);
    }

    /// Spec 7: more than `max-files` files stops discovery; exactly at the limit is fine; `0` disables the cap.
    #[test]
    fn max_files() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        for index in 0..5 {
            touch(root, &format!("app/m{index}.py"), "");
        }
        touch(root, "app/__init__.py", "");
        let discover_with = |max_files| {
            let config = Config { max_files, ..Config::default() };
            discover(root, &config, &mut Diagnostics::default(), &Budget::unlimited())
        };
        assert_eq!(discover_with(6).unwrap().files.len(), 6);
        assert!(matches!(discover_with(5), Err(Stop::Limit(_))));
        assert_eq!(discover_with(0).unwrap().files.len(), 6);
    }

    #[cfg(unix)]
    #[test]
    fn symlinks_are_not_followed() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        touch(root, "real/a.py", "");
        std::os::unix::fs::symlink(root.join("real"), root.join("link")).unwrap();
        std::os::unix::fs::symlink(root.join("real/a.py"), root.join("b.py")).unwrap();
        let (names, _) = modules(root, &Config::default());
        assert_eq!(names, ["real.a"]);
    }
}
