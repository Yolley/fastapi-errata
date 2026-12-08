//! Command line front end, shared by the `errata` binary and the Python console script.
//!
//! # Exit status
//!
//! Always `0`, whatever goes wrong: the command runs in image builds and entrypoints, where documentation must
//! never block a release or a launch. Problems go to stderr. `--strict` opts into a non-zero status
//! ([`STRICT_FAILURE`]) for CI jobs that want to notice them.
//!
//! Nothing is printed with a macro that panics when the stream is closed: every write ignores its error, and the
//! map is written before any summary. Paths and messages are printed with control characters escaped, so a file
//! name cannot rewrite the terminal.

use std::borrow::Cow;
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io::Write as _;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::{Path, PathBuf};

use errata_core::explain::{Explanation, Query, StepKind};
use errata_core::{DiagnosticKind, PartialConfig, ScanReport, ScanRequest};

/// Exit status of a failed run under `--strict`.
pub const STRICT_FAILURE: u8 = 2;

/// Set in the environment of a worker process: the `errata` binary then runs the command itself instead of
/// supervising a worker (see `main.rs`).
pub const WORKER_ENV: &str = "ERRATA_WORKER";

const USAGE: &str = "\
errata: document the HTTP errors every API route can return

USAGE:
    errata generate [OPTIONS]    Scan the project and write the error map
    errata why <MODULE:QUALNAME> [<ERROR>] [OPTIONS]
                                 Print a call chain from the function to a raise site of each of its errors
                                 (or of the errors matching the pattern ERROR, e.g. NotFound or 404)
    errata --version
    errata --help

OPTIONS:
    --root <DIR>        Project root (default: current directory)
    --config <FILE>     Configuration file (default: errata.toml or [tool.errata] in pyproject.toml)
    --output <FILE>     Where to write the map (default: the `output` setting, errata.json)
    --stdout            Print the map instead of writing it
    --ignore <PATTERN>  Leave matching errors out; repeatable, replaces the `ignore` setting
    --threads <N>       Worker threads (default: min(cores, 8))
    --stats             Print counters and timings to stderr
    --quiet             Print nothing but hard failures
    --strict            Exit with status 2 when the scan reports problems (default: always exit 0)
";

// Independent command line switches, not a state machine.
#[allow(clippy::struct_excessive_bools)]
#[derive(Debug, Default)]
struct Options {
    root: Option<PathBuf>,
    config: Option<PathBuf>,
    output: Option<PathBuf>,
    stdout: bool,
    ignore: Vec<String>,
    threads: Option<u32>,
    stats: bool,
    quiet: bool,
    strict: bool,
}

#[derive(Debug)]
enum Command {
    Generate(Options),
    Why { options: Options, function: String, error: Option<String> },
    Help,
    Version,
}

/// Run the CLI with `args` (without the program name) and return the process exit status.
pub fn run<I>(args: I) -> u8
where
    I: IntoIterator<Item = OsString>,
{
    let args: Vec<OsString> = args.into_iter().collect();
    // `--strict` is looked up before parsing so that a usage error can honour it too.
    let strict = is_strict(&args);
    match catch_unwind(AssertUnwindSafe(|| run_inner(args))) {
        Ok(Ok(())) => 0,
        Ok(Err(message)) => {
            // Untrusted parts (paths, arguments) are escaped where the message is built.
            print_error(&format!("errata: {message}\n"));
            if strict { STRICT_FAILURE } else { 0 }
        }
        Err(_) => {
            print_error("errata: internal panic; no map was written\n");
            if strict { STRICT_FAILURE } else { 0 }
        }
    }
}

/// Is `--strict` among the arguments (looked up before parsing, so a usage error honours it too)?
pub fn is_strict(args: &[OsString]) -> bool {
    args.iter().any(|arg| arg == "--strict")
}

/// Do these arguments run a scan (`generate`, `why`)? Those are the commands the binary runs in a supervised
/// worker process; help, version and usage errors run directly.
pub fn runs_a_scan(args: &[OsString]) -> bool {
    matches!(parse(args.to_vec()), Ok(Command::Generate(_) | Command::Why { .. }))
}

/// Write to stderr, ignoring errors (a closed pipe must not end the run).
pub fn print_error(text: &str) {
    let mut stderr = std::io::stderr().lock();
    let _ = stderr.write_all(text.as_bytes()).and_then(|()| stderr.flush());
}

/// `text` with control characters escaped (`\n`, `\u{1b}`): paths and messages come from the scanned tree.
pub fn escape(text: &str) -> Cow<'_, str> {
    if !text.chars().any(char::is_control) {
        return Cow::Borrowed(text);
    }
    let mut escaped = String::with_capacity(text.len() + 8);
    for character in text.chars() {
        if character.is_control() {
            escaped.extend(character.escape_default());
        } else {
            escaped.push(character);
        }
    }
    Cow::Owned(escaped)
}

fn run_inner(args: Vec<OsString>) -> Result<(), String> {
    match parse(args)? {
        Command::Help => {
            print_error(USAGE);
            Ok(())
        }
        Command::Version => {
            print_error(&format!("{}\n", errata_core::model::generator()));
            Ok(())
        }
        Command::Generate(options) => generate(&options),
        Command::Why { options, function, error } => why(&options, function, error),
    }
}

fn parse(args: Vec<OsString>) -> Result<Command, String> {
    use lexopt::prelude::{Long, Short, Value};

    let mut parser = lexopt::Parser::from_args(args);
    let mut options = Options::default();
    let mut subcommand: Option<String> = None;
    let mut positionals: Vec<String> = Vec::new();
    while let Some(arg) = parser.next().map_err(|error| escape(&error.to_string()).into_owned())? {
        match arg {
            Short('h') | Long("help") => return Ok(Command::Help),
            Short('V') | Long("version") => return Ok(Command::Version),
            Long("root") => options.root = Some(path_value(&mut parser)?),
            Long("config") => options.config = Some(path_value(&mut parser)?),
            Long("output") | Short('o') => options.output = Some(path_value(&mut parser)?),
            Long("stdout") => options.stdout = true,
            Long("ignore") => options.ignore.push(string_value(&mut parser)?),
            Long("threads") => {
                let text = string_value(&mut parser)?;
                options.threads =
                    Some(text.parse().map_err(|_| format!("--threads expects a number, got `{}`", escape(&text)))?);
            }
            Long("stats") => options.stats = true,
            Long("quiet") | Short('q') => options.quiet = true,
            Long("strict") => options.strict = true,
            Value(value) if subcommand.is_none() => subcommand = Some(value.to_string_lossy().into_owned()),
            Value(value) if subcommand.as_deref() == Some("why") && positionals.len() < 2 => {
                positionals.push(value.to_string_lossy().into_owned());
            }
            other => return Err(format!("{}\n\n{USAGE}", escape(&other.unexpected().to_string()))),
        }
    }
    match subcommand.as_deref() {
        Some("generate") => Ok(Command::Generate(options)),
        Some("why") => {
            let mut positionals = positionals.into_iter();
            let Some(function) = positionals.next() else {
                return Err(format!("`why` needs a function key such as app.api:get_listing\n\n{USAGE}"));
            };
            Ok(Command::Why { options, function, error: positionals.next() })
        }
        Some(other) => Err(format!("unknown command `{}`\n\n{USAGE}", escape(other))),
        None => Ok(Command::Help),
    }
}

fn path_value(parser: &mut lexopt::Parser) -> Result<PathBuf, String> {
    parser.value().map(PathBuf::from).map_err(|error| escape(&error.to_string()).into_owned())
}

fn string_value(parser: &mut lexopt::Parser) -> Result<String, String> {
    let value = parser.value().map_err(|error| escape(&error.to_string()).into_owned())?;
    value.into_string().map_err(|_| "argument is not valid UTF-8".to_owned())
}

fn generate(options: &Options) -> Result<(), String> {
    let root = options.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let overrides = PartialConfig {
        ignore: (!options.ignore.is_empty()).then(|| options.ignore.clone()),
        threads: options.threads,
        ..PartialConfig::default()
    };
    let request = ScanRequest { root: root.clone(), config_file: options.config.clone(), overrides: Some(overrides) };
    let (config, _) = errata_core::resolve_config(&request);
    let report = errata_core::scan(&request);

    // The map first: a summary that cannot be printed must not cost the map.
    let json = report.map.to_json();
    let written = if options.stdout {
        let mut stdout = std::io::stdout().lock();
        stdout
            .write_all(json.as_bytes())
            .and_then(|()| stdout.write_all(b"\n"))
            .and_then(|()| stdout.flush())
            .map(|()| None)
            .map_err(|error| error.to_string())
    } else {
        let target = options.output.clone().unwrap_or_else(|| root.join(&config.output));
        write_atomically(&target, json.as_bytes())
            .map(|()| Some(target.clone()))
            .map_err(|error| format!("cannot write {}: {error}", escape(&target.display().to_string())))
    };
    if !options.quiet {
        let mut summary = render_summary(&report, options.stats);
        if let Ok(Some(target)) = &written {
            let _ = writeln!(summary, "errata: wrote {}", escape(&target.display().to_string()));
        }
        print_error(&summary);
    }
    written?;

    if options.strict && report.diagnostics.iter().any(|diagnostic| is_failure(diagnostic.kind)) {
        return Err("the scan reported problems (see above)".to_owned());
    }
    Ok(())
}

fn why(options: &Options, function: String, error: Option<String>) -> Result<(), String> {
    let root = options.root.clone().unwrap_or_else(|| PathBuf::from("."));
    let overrides = PartialConfig {
        ignore: (!options.ignore.is_empty()).then(|| options.ignore.clone()),
        threads: options.threads,
        ..PartialConfig::default()
    };
    let request = ScanRequest { root, config_file: options.config.clone(), overrides: Some(overrides) };
    let query = Query { function, error };
    let (explanation, report) = errata_core::why(&request, &query);
    let text = render_why(&query, &explanation, &report, options.quiet);
    let mut stdout = std::io::stdout().lock();
    stdout.write_all(text.as_bytes()).and_then(|()| stdout.flush()).map_err(|error| error.to_string())?;
    if options.strict && report.diagnostics.iter().any(|diagnostic| is_failure(diagnostic.kind)) {
        return Err("the scan reported problems".to_owned());
    }
    Ok(())
}

fn render_why(query: &Query, explanation: &Explanation, report: &ScanReport, quiet: bool) -> String {
    let mut text = String::new();
    if !quiet {
        for diagnostic in report.diagnostics.iter().filter(|diagnostic| is_failure(diagnostic.kind)) {
            let _ = writeln!(text, "errata: {:?}: {}", diagnostic.kind, escape(&diagnostic.message));
        }
    }
    let function = escape(&query.function);
    let pattern = escape(query.error.as_deref().unwrap_or(""));
    if explanation.invalid_pattern {
        let _ = writeln!(text, "`{pattern}` is not an error pattern");
        return text;
    }
    if !explanation.found {
        let _ = writeln!(text, "{function} is not in the map: it raises no documented error (or the key is wrong)");
        return text;
    }
    if explanation.chains.is_empty() {
        let _ = writeln!(text, "{function} has no error matching `{pattern}`");
        return text;
    }
    for chain in &explanation.chains {
        let error = &chain.error;
        let name = match (&error.module, &error.name) {
            (Some(module), Some(name)) => escape(&format!("{module}:{name}")).into_owned(),
            _ => format!(
                "inline {}",
                error.detail.as_deref().map_or_else(|| "(dynamic detail)".to_owned(), |d| format!("{d:?}"))
            ),
        };
        let _ = writeln!(text, "{} {name}", error.status);
        for (index, step) in chain.steps.iter().enumerate() {
            let action = match &step.kind {
                StepKind::Call => "calls",
                StepKind::Raise => "raises",
                StepKind::RaisingArgument { .. } => "passes",
            };
            let _ = write!(
                text,
                "  {:indent$}{} ({}:{}) {action}",
                "",
                escape(&step.function),
                escape(&step.path),
                step.line,
                indent = index * 2
            );
            if let StepKind::RaisingArgument { callee } = &step.kind {
                let _ = write!(text, " it to raising parameter of {}", escape(callee));
            }
            text.push('\n');
        }
    }
    text
}

/// Diagnostics that mean the map is incomplete, as opposed to notes about the analysed code.
fn is_failure(kind: DiagnosticKind) -> bool {
    matches!(kind, DiagnosticKind::Config | DiagnosticKind::Io | DiagnosticKind::Panic | DiagnosticKind::Timeout)
}

fn render_summary(report: &ScanReport, with_stats: bool) -> String {
    let mut text = String::new();
    for diagnostic in &report.diagnostics {
        let location = match (&diagnostic.path, diagnostic.line) {
            (Some(path), Some(line)) => format!("{}:{line}: ", escape(path)),
            (Some(path), None) => format!("{}: ", escape(path)),
            _ => String::new(),
        };
        let _ = writeln!(text, "errata: {:?}: {location}{}", diagnostic.kind, escape(&diagnostic.message));
    }
    let stats = &report.stats;
    let _ = writeln!(
        text,
        "errata: {} errors across {} functions ({} files, {:.1} ms)",
        report.map.errors.len(),
        report.map.functions.len(),
        stats.files,
        micros_to_ms(stats.total_us),
    );
    if with_stats {
        let _ = writeln!(
            text,
            "  files {} (skipped {}), {} bytes, {} threads\n  functions {}, classes {} ({} error classes)\n  \
             raise sites {}, call sites {} ({} resolved)\n  discover {:.2} ms, parse {:.2} ms, link {:.2} ms, \
             propagate {:.2} ms",
            stats.files,
            stats.files_skipped,
            stats.bytes,
            stats.threads,
            stats.functions,
            stats.classes,
            stats.error_classes,
            stats.raise_sites,
            stats.call_sites,
            stats.call_sites_resolved,
            micros_to_ms(stats.discover_us),
            micros_to_ms(stats.parse_us),
            micros_to_ms(stats.link_us),
            micros_to_ms(stats.propagate_us),
        );
    }
    text
}

#[allow(clippy::cast_precision_loss)]
fn micros_to_ms(micros: u64) -> f64 {
    micros as f64 / 1000.0
}

/// Write through a temporary file in the target's directory and rename, so a reader never sees a half-written
/// map. The temporary file is created exclusively (`create_new`: never an existing file, never through a
/// symlink) under an unpredictable name, and removed when anything fails.
fn write_atomically(target: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let directory = target.parent().filter(|parent| !parent.as_os_str().is_empty()).unwrap_or(Path::new("."));
    fs::create_dir_all(directory)?;
    let stem = target.file_name().map_or_else(|| "errata.json".into(), |name| name.to_string_lossy().into_owned());
    let (temporary, mut file) = create_temporary(directory, &stem)?;
    let written = file.write_all(bytes).and_then(|()| file.sync_all()).and_then(|()| {
        drop(file);
        fs::rename(&temporary, target)
    });
    if written.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    written
}

/// A new file `.<stem>.<random>.tmp` in `directory`, created exclusively.
fn create_temporary(directory: &Path, stem: &str) -> std::io::Result<(PathBuf, fs::File)> {
    let mut last_error = None;
    for attempt in 0..16u32 {
        // `RandomState` is seeded from the operating system's randomness; mixing in the time, the process and the
        // attempt keeps names distinct even where it is not.
        let mut hasher = std::collections::hash_map::RandomState::new().build_hasher();
        hasher.write_u32(std::process::id());
        hasher.write_u32(attempt);
        if let Ok(since) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            hasher.write_u128(since.as_nanos());
        }
        let path = directory.join(format!(".{stem}.{:016x}.tmp", hasher.finish()));
        match fs::OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => last_error = Some(error),
            Err(error) => return Err(error),
        }
    }
    Err(last_error.unwrap_or_else(|| std::io::Error::other("cannot create a temporary file")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn args(items: &[&str]) -> Vec<OsString> {
        items.iter().map(OsString::from).collect()
    }

    #[test]
    fn unknown_flag_exits_zero_unless_strict() {
        assert_eq!(run(args(&["generate", "--nope"])), 0);
        assert_eq!(run(args(&["generate", "--nope", "--strict"])), STRICT_FAILURE);
    }

    #[test]
    fn missing_root_still_exits_zero_and_writes_an_empty_map() {
        let directory = tempfile::tempdir().unwrap();
        let output = directory.path().join("nested/errata.json");
        let status = run(args(&[
            "generate",
            "--quiet",
            "--root",
            directory.path().join("does-not-exist").to_str().unwrap(),
            "--output",
            output.to_str().unwrap(),
        ]));
        assert_eq!(status, 0);
        let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(output).unwrap()).unwrap();
        assert_eq!(value["version"], 1);
    }

    fn project() -> tempfile::TempDir {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        fs::create_dir_all(root.join("app")).unwrap();
        fs::write(
            root.join("app/errors.py"),
            "from fastapi import HTTPException\n\nclass NotFound(HTTPException):\n    STATUS_CODE = 404\n",
        )
        .unwrap();
        fs::write(
            root.join("app/api.py"),
            "from app.errors import NotFound\n\ndef route():\n    helper()\n\ndef helper():\n    raise NotFound()\n",
        )
        .unwrap();
        directory
    }

    #[test]
    fn generate_writes_the_map() {
        let directory = project();
        let output = directory.path().join("errata.json");
        let root = directory.path().to_str().unwrap();
        assert_eq!(run(args(&["generate", "--quiet", "--root", root, "--threads", "2"])), 0);
        let value: serde_json::Value = serde_json::from_str(&fs::read_to_string(output).unwrap()).unwrap();
        assert_eq!(value["functions"]["app.api:route"], serde_json::json!([0]));
    }

    #[test]
    fn why_renders_a_chain_and_exits_zero() {
        let directory = project();
        let root = directory.path().to_str().unwrap();
        let request = ScanRequest { root: directory.path().to_path_buf(), ..ScanRequest::default() };
        let query = Query { function: "app.api:route".into(), error: None };
        let (explanation, report) = errata_core::why(&request, &query);
        let text = render_why(&query, &explanation, &report, false);
        assert!(text.contains("404 app.errors:NotFound"), "{text}");
        assert!(text.contains("app.api:route (app/api.py:4) calls"), "{text}");
        assert!(text.contains("app.api:helper (app/api.py:7) raises"), "{text}");
        let missing = Query { function: "app.api:nope".into(), error: None };
        let (explanation, report) = errata_core::why(&request, &missing);
        assert!(render_why(&missing, &explanation, &report, false).contains("is not in the map"));
        let bad = Query { function: "app.api:route".into(), error: Some("not a pattern".into()) };
        let (explanation, report) = errata_core::why(&request, &bad);
        assert!(render_why(&bad, &explanation, &report, false).contains("is not an error pattern"));
        assert_eq!(run(args(&["why", "app.api:route", "404", "--root", root, "--quiet"])), 0);
        assert_eq!(run(args(&["why", "--root", root])), 0);
        assert_eq!(run(args(&["why", "--root", root, "--strict"])), STRICT_FAILURE);
    }

    #[test]
    fn control_characters_are_escaped() {
        assert_eq!(escape("app/x.py"), "app/x.py");
        assert_eq!(escape("a\nb\u{1b}[31m\r"), "a\\nb\\u{1b}[31m\\r");
        let report = ScanReport::failed(DiagnosticKind::Io, "bad\u{1b}]0;title\u{7}name\nline");
        let summary = render_summary(&report, false);
        assert_eq!(summary.lines().count(), 2, "{summary:?}");
        assert!(!summary.contains(['\u{1b}', '\u{7}']), "{summary:?}");
        assert!(summary.contains("bad\\u{1b}]0;title\\u{7}name\\nline"), "{summary:?}");
    }

    #[test]
    fn the_temporary_file_is_new_and_cleaned_up() {
        let directory = tempfile::tempdir().unwrap();
        let target = directory.path().join("errata.json");
        write_atomically(&target, b"{}").unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"{}");
        // A symlink planted at the old predictable name is neither followed nor overwritten.
        #[cfg(unix)]
        {
            let victim = directory.path().join("victim");
            fs::write(&victim, b"keep").unwrap();
            std::os::unix::fs::symlink(
                &victim,
                directory.path().join(format!("errata.json.{}.tmp", std::process::id())),
            )
            .unwrap();
            write_atomically(&target, b"{\"a\":1}").unwrap();
            assert_eq!(fs::read(&victim).unwrap(), b"keep");
        }
        // Only the target (and the planted link) remain: no temporary file is left behind.
        let names: Vec<String> = fs::read_dir(directory.path())
            .unwrap()
            .map(|entry| entry.unwrap().file_name().into_string().unwrap())
            .collect();
        let temporary = |name: &&String| name.starts_with('.') && name.rsplit('.').next() == Some("tmp");
        assert_eq!(names.iter().filter(temporary).count(), 0, "{names:?}");
        // A rename that fails (the target is a directory) removes the temporary file.
        let blocked = directory.path().join("blocked");
        fs::create_dir_all(blocked.join("inside")).unwrap();
        assert!(write_atomically(&blocked, b"{}").is_err());
        let leftovers = fs::read_dir(directory.path())
            .unwrap()
            .filter(|entry| entry.as_ref().unwrap().file_name().to_string_lossy().starts_with(".blocked."))
            .count();
        assert_eq!(leftovers, 0);
    }

    #[test]
    fn scan_commands_are_recognised() {
        assert!(runs_a_scan(&args(&["generate", "--root", "x"])));
        assert!(runs_a_scan(&args(&["why", "a:b", "--root", "x"])));
        assert!(!runs_a_scan(&args(&["--help"])));
        assert!(!runs_a_scan(&args(&["generate", "--nope"])));
        assert!(!runs_a_scan(&args(&[])));
    }

    #[test]
    fn unwritable_output_exits_zero() {
        let directory = tempfile::tempdir().unwrap();
        let blocker = directory.path().join("file");
        fs::write(&blocker, b"x").unwrap();
        let output = blocker.join("errata.json");
        let root = directory.path().to_str().unwrap();
        assert_eq!(run(args(&["generate", "--quiet", "--root", root, "--output", output.to_str().unwrap()])), 0);
    }
}
