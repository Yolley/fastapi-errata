//! The scan pipeline: discover → parse + extract (parallel) → link → propagate → emit.
//!
//! Parsing runs only on scoped worker threads with an explicit stack size, pulling file indices from an atomic
//! counter; the calling thread never parses. Each worker reuses its read buffer and line index, drops a file's
//! AST before taking the next file, analyses every file under `catch_unwind`, and checks the deadline between
//! files. Results are placed by file index, so nothing downstream depends on thread count or completion order.
//!
//! Every later stage checks the time budget inside its input-dependent loops ([`Budget`]) and stops at a hard
//! limit (files, graph nodes and edges, propagation memory) with an empty map and a `limit` diagnostic.

use std::cell::Cell;
use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use ruff_python_ast::Mod;
use ruff_python_parser::{Mode, ParseOptions};

use crate::config::Config;
use crate::emit;
use crate::graph::explain::{Explanation, Query};
use crate::graph::propagate;
use crate::graph::{self, Options};
use crate::model::{Diagnostic, DiagnosticKind, ErrorMap, MAX_DIAGNOSTICS, ScanReport, Stats};
use crate::patterns::Pattern;
use crate::resolve::Resolver;
use crate::resolve::classes;
use crate::resolve::intern::Interner;
use crate::resolve::link::Program;
use crate::scan::discover::{self, SourceFile};
use crate::scan::extract::{self, LineIndex};
use crate::scan::facts::FileFacts;
use crate::scan::guard;
use crate::scan::pragma;

/// Stack of every worker thread. The nesting guard keeps a parse under a quarter of this in a release build
/// (measured: everything at the guard's limits at once parses in 8 MiB, release, and 16 MiB, debug; see `guard`).
/// The memory is reserved, not committed, so idle stack costs nothing.
pub(crate) const WORKER_STACK_BYTES: usize = 64 * 1024 * 1024;
/// Upper bound on worker threads when `threads = 0`.
const MAX_DEFAULT_THREADS: usize = 8;
/// Upper bound on worker threads whatever `threads` says.
const MAX_THREADS: usize = 64;

/// Why a stage stopped before producing its result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Stop {
    /// The time budget ran out.
    Timeout,
    /// A hard limit was exceeded; the message says which.
    Limit(String),
}

/// The scan's wall-clock budget, checked inside input-dependent loops. Reads the clock on every 64th check, so a
/// check costs a counter increment; once expired it stays expired.
#[derive(Debug, Default)]
pub(crate) struct Budget {
    deadline: Option<Instant>,
    checks: Cell<u32>,
    expired: Cell<bool>,
}

impl Budget {
    pub(crate) fn new(deadline: Option<Instant>) -> Self {
        Self { deadline, ..Self::default() }
    }

    /// No deadline.
    #[cfg(test)]
    pub(crate) fn unlimited() -> Self {
        Self::default()
    }

    pub(crate) fn expired(&self) -> bool {
        if self.expired.get() {
            return true;
        }
        if self.deadline.is_none() {
            return false;
        }
        let checks = self.checks.get().wrapping_add(1);
        self.checks.set(checks);
        checks.is_multiple_of(64) && self.expired_now()
    }

    /// Already expired.
    #[cfg(test)]
    pub(crate) fn expired_already() -> Self {
        let budget = Self::default();
        budget.expired.set(true);
        budget
    }

    /// Read the clock now.
    pub(crate) fn expired_now(&self) -> bool {
        let expired = self.deadline.is_some_and(|deadline| Instant::now() >= deadline);
        if expired {
            self.expired.set(true);
        }
        expired || self.expired.get()
    }
}

/// Diagnostics collected during a scan; capped when the report is built.
#[derive(Debug, Default)]
pub(crate) struct Diagnostics {
    items: Vec<Diagnostic>,
}

impl Diagnostics {
    pub(crate) fn push(&mut self, kind: DiagnosticKind, path: Option<String>, line: Option<u32>, message: String) {
        // Keep one more than the cap so `finish` knows to mark the truncation; drop the rest early.
        if self.items.len() <= MAX_DIAGNOSTICS {
            self.items.push(Diagnostic { kind, path, line, message });
        }
    }

    pub(crate) fn extend(&mut self, items: Vec<Diagnostic>) {
        for item in items {
            if self.items.len() > MAX_DIAGNOSTICS {
                break;
            }
            self.items.push(item);
        }
    }

    #[cfg(test)]
    pub(crate) fn items(&self) -> &[Diagnostic] {
        &self.items
    }

    /// At most [`MAX_DIAGNOSTICS`] entries, the last one a `Truncated` marker when some were dropped.
    pub(crate) fn finish(mut self) -> Vec<Diagnostic> {
        if self.items.len() > MAX_DIAGNOSTICS {
            self.items.truncate(MAX_DIAGNOSTICS - 1);
            self.items.push(Diagnostic {
                kind: DiagnosticKind::Truncated,
                path: None,
                line: None,
                message: format!("more than {MAX_DIAGNOSTICS} diagnostics; the rest were dropped"),
            });
        }
        self.items
    }
}

fn micros(since: Instant) -> u64 {
    u64::try_from(since.elapsed().as_micros()).unwrap_or(u64::MAX)
}

/// Run every stage for `root` under `config`. `diagnostics` already holds what configuration loading reported.
pub(crate) fn run(root: &Path, config: &Config, diagnostics: Vec<Diagnostic>) -> ScanReport {
    analyse(root, config, diagnostics, None).0
}

/// [`run`], optionally keeping provenance and answering an explanation query before the program is dropped.
pub(crate) fn analyse(
    root: &Path,
    config: &Config,
    diagnostics: Vec<Diagnostic>,
    query: Option<&Query>,
) -> (ScanReport, Option<Explanation>) {
    let start = Instant::now();
    let deadline = (config.timeout_ms > 0).then(|| start + Duration::from_millis(config.timeout_ms));
    let budget = Budget::new(deadline);
    let mut diagnostics = Diagnostics { items: diagnostics };
    let mut stats = Stats::default();
    let result = analyse_stages(root, config, &budget, &mut diagnostics, &mut stats, query, start);
    stats.total_us = micros(start);
    match result {
        Ok((map, explanation)) => (ScanReport { map, diagnostics: diagnostics.finish(), stats }, explanation),
        Err(stop) => {
            let (kind, message) = match stop {
                Stop::Timeout => (
                    DiagnosticKind::Timeout,
                    format!("the scan exceeded timeout-ms ({} ms); no map was produced", config.timeout_ms),
                ),
                Stop::Limit(message) => (DiagnosticKind::Limit, format!("{message}; no map was produced")),
            };
            diagnostics.push(kind, None, None, message);
            (ScanReport { map: ErrorMap::empty(), diagnostics: diagnostics.finish(), stats }, None)
        }
    }
}

fn check(budget: &Budget) -> Result<(), Stop> {
    if budget.expired_now() { Err(Stop::Timeout) } else { Ok(()) }
}

fn analyse_stages(
    root: &Path,
    config: &Config,
    budget: &Budget,
    diagnostics: &mut Diagnostics,
    stats: &mut Stats,
    query: Option<&Query>,
    start: Instant,
) -> Result<(ErrorMap, Option<Explanation>), Stop> {
    let discovered = discover::discover(root, config, diagnostics, budget)?;
    stats.discover_us = micros(start);
    stats.files_skipped = discovered.skipped;
    check(budget)?;

    let parse_start = Instant::now();
    let parsed = parse_all(&discovered.files, config, budget.deadline);
    stats.parse_us = micros(parse_start);
    stats.threads = parsed.threads;
    stats.bytes = parsed.bytes;
    stats.files_skipped += parsed.skipped;
    if parsed.threads == 0 && !discovered.files.is_empty() {
        diagnostics.push(DiagnosticKind::Io, None, None, "could not start any worker thread".to_owned());
    }
    let mut files: Vec<FileFacts> = Vec::with_capacity(parsed.outcomes.len());
    let mut paths: Vec<String> = Vec::with_capacity(parsed.outcomes.len());
    for (index, outcome) in parsed.outcomes.into_iter().enumerate() {
        let Some(outcome) = outcome else { continue };
        diagnostics.extend(outcome.diagnostics);
        if let Some(mut facts) = outcome.facts {
            diagnostics.extend(std::mem::take(&mut facts.diagnostics));
            files.push(facts);
            paths.push(discovered.files[index].display.clone());
        }
    }
    stats.files = files.len() as u32;
    if parsed.timed_out {
        return Err(Stop::Timeout);
    }
    check(budget)?;

    let link_start = Instant::now();
    let mut strings = Interner::with_capacity(16 * 1024, 512 * 1024);
    let program = Program::merge(files, paths, &mut strings);
    check(budget)?;
    let mut resolver = Resolver::new(&program, strings, config);
    check(budget)?;
    let mut table = classes::build(&mut resolver, config, diagnostics, budget).ok_or(Stop::Timeout)?;
    stats.functions = program.funcs.len() as u32;
    stats.classes = program.classes.len() as u32;
    stats.error_classes = table.error_class_count();
    stats.raise_sites =
        program.files.iter().flat_map(|file| &file.functions).map(|func| func.raises.len() as u32).sum();
    let options = Options { provenance: query.is_some() };
    let graph = graph::build(&mut resolver, &mut table, config, diagnostics, stats, options, budget)?;
    stats.link_us = micros(link_start);
    check(budget)?;

    let propagate_start = Instant::now();
    let words = table.errors.len().div_ceil(64);
    let row_bytes = (graph.nodes.len() + graph.masks.len()).saturating_mul(words).saturating_mul(8);
    if row_bytes > MAX_ROW_BYTES {
        return Err(Stop::Limit(format!(
            "propagation would need {} MiB for {} functions × {} errors (limit {} MiB)",
            row_bytes >> 20,
            graph.nodes.len(),
            table.errors.len(),
            MAX_ROW_BYTES >> 20
        )));
    }
    let mask_bits = graph::mask_bits(&resolver, &table, &graph, words, budget).ok_or(Stop::Timeout)?;
    let rows = propagate::solve(&graph, words, &mask_bits, budget).ok_or(Stop::Timeout)?;
    let ignore = ignore_row(&resolver, &table, config, diagnostics, words);
    let map = emit::emit(&resolver, &table, &graph, &rows, &ignore, budget)?;
    stats.propagate_us = micros(propagate_start);
    let explanation = match query {
        Some(query) => Some(
            crate::graph::explain::explain(&resolver, &table, &graph, &rows, &mask_bits, &ignore, query, budget)
                .ok_or(Stop::Timeout)?,
        ),
        None => None,
    };
    check(budget)?;
    Ok((map, explanation))
}

/// Cap on the propagation rows and mask rows together, in bytes: one bit per (function context, error) pair.
/// Propagation holds the rows twice (the solution and the direct sets), so at the cap they cost 128 MiB. With the
/// other caps (graph: [`graph::MAX_NODES`] nodes ≈ 30 MiB, [`graph::MAX_EDGES`] edges = 80 MiB; map:
/// [`emit::MAX_PAIRS`] pairs ≈ 50 MiB) the worst case stays in the low hundreds of MiB.
pub(crate) const MAX_ROW_BYTES: usize = 64 << 20;

/// The configured `ignore` patterns as a row over the error table.
fn ignore_row(
    resolver: &Resolver<'_>,
    table: &classes::ErrorTable,
    config: &Config,
    diagnostics: &mut Diagnostics,
    words: usize,
) -> Vec<u64> {
    let mut row = vec![0u64; words];
    let mut patterns = Vec::new();
    for text in &config.ignore {
        match Pattern::parse(text) {
            Some(pattern) => patterns.push(pattern),
            None => diagnostics.push(
                DiagnosticKind::Pattern,
                None,
                None,
                format!("invalid error pattern `{text}` in `ignore`; it matches nothing"),
            ),
        }
    }
    if patterns.is_empty() {
        return row;
    }
    for error in 0..table.errors.len() {
        if patterns.iter().any(|pattern| classes::pattern_matches(resolver, table, error as u32, pattern)) {
            row[error / 64] |= 1 << (error % 64);
        }
    }
    row
}

// -------------------------------------------------------------------------------------------------------------
// Parallel parse + extract.

#[derive(Debug, Default)]
pub(crate) struct FileOutcome {
    pub(crate) facts: Option<FileFacts>,
    diagnostics: Vec<Diagnostic>,
    bytes: u64,
    skipped: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub(crate) outcomes: Vec<Option<FileOutcome>>,
    threads: u32,
    bytes: u64,
    skipped: u32,
    timed_out: bool,
}

fn thread_count(config: &Config, files: usize) -> usize {
    let wanted = if config.threads == 0 {
        std::thread::available_parallelism().map_or(1, std::num::NonZero::get).min(MAX_DEFAULT_THREADS)
    } else {
        config.threads as usize
    };
    wanted.clamp(1, files.clamp(1, MAX_THREADS))
}

pub(crate) fn parse_all(files: &[SourceFile], config: &Config, deadline: Option<Instant>) -> Parsed {
    let mut parsed = Parsed::default();
    if files.is_empty() {
        return parsed;
    }
    let next = AtomicUsize::new(0);
    let timed_out = AtomicBool::new(false);
    let max_file_size = config.max_file_size;
    let wanted = thread_count(config, files.len());
    let results: Vec<Vec<(usize, FileOutcome)>> = std::thread::scope(|scope| {
        let mut handles = Vec::with_capacity(wanted);
        for _ in 0..wanted {
            let worker = || worker(files, &next, &timed_out, deadline, max_file_size);
            if let Ok(handle) = std::thread::Builder::new()
                .name("errata-worker".to_owned())
                .stack_size(WORKER_STACK_BYTES)
                .spawn_scoped(scope, worker)
            {
                handles.push(handle);
            }
        }
        parsed.threads = handles.len() as u32;
        handles.into_iter().filter_map(|handle| handle.join().ok()).collect()
    });
    parsed.timed_out = timed_out.load(Ordering::Relaxed);
    parsed.outcomes = (0..files.len()).map(|_| None).collect();
    for (index, outcome) in results.into_iter().flatten() {
        parsed.bytes += outcome.bytes;
        parsed.skipped += u32::from(outcome.skipped);
        if let Some(slot) = parsed.outcomes.get_mut(index) {
            *slot = Some(outcome);
        }
    }
    parsed
}

fn worker(
    files: &[SourceFile],
    next: &AtomicUsize,
    timed_out: &AtomicBool,
    deadline: Option<Instant>,
    max_file_size: u64,
) -> Vec<(usize, FileOutcome)> {
    let mut buffer: Vec<u8> = Vec::new();
    let mut lines = LineIndex::default();
    let mut out = Vec::new();
    loop {
        if deadline.is_some_and(|deadline| Instant::now() >= deadline) {
            timed_out.store(true, Ordering::Relaxed);
            break;
        }
        let index = next.fetch_add(1, Ordering::Relaxed);
        let Some(file) = files.get(index) else { break };
        let outcome = catch_unwind(AssertUnwindSafe(|| analyse_file(file, max_file_size, &mut buffer, &mut lines)))
            .unwrap_or_else(|payload| FileOutcome {
                diagnostics: vec![Diagnostic {
                    kind: DiagnosticKind::Panic,
                    path: Some(file.display.clone()),
                    line: None,
                    message: crate::panic_message(payload.as_ref()),
                }],
                ..FileOutcome::default()
            });
        out.push((index, outcome));
    }
    out
}

fn file_diagnostic(file: &SourceFile, kind: DiagnosticKind, line: Option<u32>, message: String) -> Diagnostic {
    Diagnostic { kind, path: Some(file.display.clone()), line, message }
}

fn analyse_file(file: &SourceFile, max_file_size: u64, buffer: &mut Vec<u8>, lines: &mut LineIndex) -> FileOutcome {
    let mut outcome = FileOutcome::default();
    buffer.clear();
    let read =
        File::open(&file.path).and_then(|handle| handle.take(max_file_size.saturating_add(1)).read_to_end(buffer));
    if let Err(error) = read {
        outcome.diagnostics.push(file_diagnostic(file, DiagnosticKind::Io, None, format!("cannot read file: {error}")));
        return outcome;
    }
    outcome.bytes = buffer.len() as u64;
    if outcome.bytes > max_file_size {
        outcome.skipped = true;
        outcome.diagnostics.push(file_diagnostic(
            file,
            DiagnosticKind::Skipped,
            None,
            format!("file is over max-file-size ({max_file_size} bytes)"),
        ));
        return outcome;
    }
    let Ok(source) = std::str::from_utf8(buffer) else {
        outcome.skipped = true;
        outcome.diagnostics.push(file_diagnostic(file, DiagnosticKind::Skipped, None, "not valid UTF-8".to_owned()));
        return outcome;
    };
    let source = source.strip_prefix('\u{feff}').unwrap_or(source);
    if let Err(reason) = guard::check(source) {
        outcome.skipped = true;
        outcome.diagnostics.push(file_diagnostic(file, DiagnosticKind::Skipped, None, reason));
        return outcome;
    }
    let parsed = ruff_python_parser::parse_unchecked(source, ParseOptions::from(Mode::Module));
    lines.reset(source);
    if let Some(first) = parsed.errors().first() {
        let count = parsed.errors().len();
        outcome.diagnostics.push(file_diagnostic(
            file,
            DiagnosticKind::Syntax,
            Some(lines.line(first.location.start())),
            format!(
                "{} ({count} syntax error{} in file; analysed what parsed)",
                first.error,
                if count == 1 { "" } else { "s" }
            ),
        ));
    }
    let Mod::Module(module) = parsed.syntax() else { return outcome };
    let mut facts = extract::extract(&file.module, file.is_package, &module.body, lines);
    if memchr::memmem::find(source.as_bytes(), b"errata:").is_some() {
        pragma::scan(source, parsed.tokens(), lines, &file.display, &mut facts);
    }
    drop(parsed);
    outcome.facts = Some(facts);
    outcome
}

#[cfg(test)]
#[allow(clippy::format_push_string)] // Generated test sources.
mod tests {
    use std::fs;

    use super::*;
    use crate::config::PartialConfig;
    use crate::graph::{self, propagate};
    use crate::testing::{ERRORS, scan_default, scan_files, write_files};
    use crate::{ScanRequest, scan};

    const HANDLER: &str = "from app.errors import NotFound\n\ndef handler():\n    raise NotFound()\n";

    #[test]
    fn syntax_errors_are_analysed_as_far_as_they_parse() {
        let broken = "from app.errors import NotFound\n\ndef ok():\n    raise NotFound()\n\ndef broken(:\n    x = (\n";
        let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/broken.py", broken)]);
        scanned.expect("app.broken:ok", &["NotFound"]);
        assert_eq!(scanned.diagnostics(DiagnosticKind::Syntax), 1);
        let diagnostic = scanned.report.diagnostics.iter().find(|item| item.kind == DiagnosticKind::Syntax).unwrap();
        assert_eq!(diagnostic.path.as_deref(), Some("app/broken.py"));
        assert!(diagnostic.line.is_some());
    }

    #[test]
    fn binary_and_oversize_files_are_skipped() {
        let directory = tempfile::tempdir().unwrap();
        write_files(directory.path(), &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER)]);
        fs::write(directory.path().join("app/binary.py"), [0xff, 0xfe, 0x00, 0x80, 0x81, 0x00]).unwrap();
        fs::write(directory.path().join("app/big.py"), "x = 1\n".repeat(50_000)).unwrap();
        let request = ScanRequest {
            root: directory.path().to_path_buf(),
            config_file: None,
            overrides: Some(PartialConfig { max_file_size: Some(100_000), ..PartialConfig::default() }),
        };
        let report = scan(&request);
        assert_eq!(report.stats.files, 2);
        assert_eq!(report.stats.files_skipped, 2);
        assert_eq!(report.diagnostics.iter().filter(|item| item.kind == DiagnosticKind::Skipped).count(), 2);
        assert!(report.map.functions.contains_key("app.handler:handler"));
    }

    /// Every adversarial input of the guard's table, parsed by real workers: the scan completes, the rejected
    /// ones are skipped and the rest (including everything at the guard's limits at once) is parsed.
    #[test]
    fn adversarial_inputs_do_not_overflow() {
        let cases = crate::scan::guard::adversarial::cases();
        let mut files: Vec<(String, String)> =
            vec![("app/errors.py".into(), ERRORS.into()), ("app/handler.py".into(), HANDLER.into())];
        for (name, source, _) in &cases {
            files.push((format!("app/{name}.py"), source.clone()));
        }
        let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
        let scanned = scan_files(&borrowed, PartialConfig { max_file_size: Some(4 << 20), ..PartialConfig::default() });
        scanned.expect("app.handler:handler", &["NotFound"]);
        let rejected = cases.iter().filter(|(_, _, rejected)| *rejected).count() as u32;
        assert_eq!(scanned.report.stats.files_skipped, rejected, "{:#?}", scanned.report.diagnostics);
        assert_eq!(scanned.report.stats.files as usize, files.len() - rejected as usize);
    }

    /// `errata why` follows handler order, swallowing decorators and raising parameters like the map does.
    #[test]
    fn why_follows_handlers_decorators_and_raising_parameters() {
        let source = r"
from toolbox.exceptions import catch_exception
from app.errors import NotFound, ListingNotFound, Conflict

def raises(kind):
    if kind:
        raise ListingNotFound()
    raise Conflict()

def ordered():
    try:
        raises(1)
    except NotFound:
        raise
    except Exception:
        pass

@catch_exception(exception=Conflict)
def decorated():
    raises(1)

def fail_with(error):
    raise error

def caller():
    fail_with(NotFound())
";
        let directory = tempfile::tempdir().unwrap();
        write_files(
            directory.path(),
            &[
                ("app/errors.py", ERRORS),
                ("app/mod.py", source),
                ("errata.toml", "swallowing-decorators = [\"toolbox.exceptions.catch_exception\"]\n"),
            ],
        );
        let request = ScanRequest { root: directory.path().to_path_buf(), ..ScanRequest::default() };
        let why = |function: &str| {
            let query = crate::graph::explain::Query { function: function.into(), error: None };
            let (explanation, _) = crate::why(&request, &query);
            explanation
                .chains
                .iter()
                .map(|chain| {
                    let steps: Vec<String> = chain
                        .steps
                        .iter()
                        .map(|step| format!("{}:{}:{:?}", step.function, step.line, step.kind))
                        .collect();
                    (chain.error.name.clone().unwrap_or_default(), steps)
                })
                .collect::<Vec<_>>()
        };
        // The re-raising `except NotFound` decides `ListingNotFound` before `except Exception` can swallow it.
        assert_eq!(
            why("app.mod:ordered"),
            [(
                "ListingNotFound".to_owned(),
                vec!["app.mod:ordered:12:Call".to_owned(), "app.mod:raises:7:Raise".to_owned()]
            )]
        );
        // The decorator swallows `Conflict` (and only it).
        let decorated = why("app.mod:decorated");
        assert_eq!(decorated.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>(), ["ListingNotFound"]);
        // The argument of a raising parameter is raised on behalf of the caller, on the line of the call.
        let caller = why("app.mod:caller");
        assert_eq!(caller.len(), 1);
        assert_eq!(caller[0].0, "NotFound");
        assert_eq!(caller[0].1.len(), 1);
        assert!(caller[0].1[0].starts_with("app.mod:caller:26:RaisingArgument"), "{caller:?}");
    }

    /// A tree whose graph is large (methods × subclasses): slow to build in a debug build.
    fn wide_hierarchy(methods: usize, subclasses: usize) -> Vec<(String, String)> {
        let mut base = String::from("from fastapi import HTTPException\n\n");
        for method in 0..methods {
            base.push_str(&format!("class E{method}(HTTPException):\n    status_code = 400\n\n"));
        }
        base.push_str("class Base:\n");
        for method in 0..methods {
            base.push_str(&format!(
                "    def m{method}(self):\n        self.m{}()\n        raise E{method}()\n",
                (method + 1) % methods
            ));
        }
        let mut files = vec![("app/base.py".to_owned(), base)];
        for chunk in 0..subclasses.div_ceil(500) {
            let mut source = String::from("from app.base import Base\n");
            for index in chunk * 500..((chunk + 1) * 500).min(subclasses) {
                source.push_str(&format!("class S{index}(Base):\n    pass\n"));
            }
            files.push((format!("app/s{chunk}.py"), source));
        }
        files.push((
            "app/use.py".to_owned(),
            "from app.base import Base\ndef handler(b: Base):\n    b.m0()\n".to_owned(),
        ));
        files
    }

    fn scan_owned(files: &[(String, String)], overrides: PartialConfig) -> crate::testing::Scanned {
        let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
        scan_files(&borrowed, overrides)
    }

    /// Spec 5: a scan returns within a small margin of `timeout-ms`, whatever stage it is in. Unbounded, this tree
    /// takes about 0.7 s in a debug build (graph construction and propagation dominate).
    #[test]
    fn the_budget_bounds_graph_and_propagation() {
        let directory = tempfile::tempdir().unwrap();
        let files = wide_hierarchy(100, 1000);
        let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
        write_files(directory.path(), &borrowed);
        for timeout in [50, 200] {
            let request = ScanRequest {
                root: directory.path().to_path_buf(),
                config_file: None,
                overrides: Some(PartialConfig { timeout_ms: Some(timeout), ..PartialConfig::default() }),
            };
            let start = Instant::now();
            let report = scan(&request);
            let elapsed = start.elapsed();
            assert!(elapsed < Duration::from_millis(timeout + 450), "{timeout} ms budget took {elapsed:?}");
            let timeouts = report.diagnostics.iter().filter(|item| item.kind == DiagnosticKind::Timeout).count();
            assert_eq!(timeouts, 1, "{:#?}", report.diagnostics);
            assert!(report.map.functions.is_empty());
        }
    }

    /// Spec 5: every input-dependent stage stops on an expired budget.
    #[test]
    fn every_stage_checks_the_budget() {
        let directory = tempfile::tempdir().unwrap();
        write_files(directory.path(), &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER)]);
        let expired = Budget::expired_already();
        let mut diagnostics = Diagnostics::default();
        let discovered = discover::discover(directory.path(), &Config::default(), &mut diagnostics, &expired);
        assert!(matches!(discovered, Err(Stop::Timeout)));
        let graph = graph::Graph {
            nodes: vec![graph::GraphNode { func: 0, ctx: crate::scan::facts::NONE, emit: true }; 3],
            direct: vec![smallvec::smallvec![]; 3],
            pragma: vec![0; 3],
            masks: vec![graph::MaskSpec::default()],
            ..graph::Graph::default()
        };
        assert!(propagate::solve(&graph, 1, &[0], &expired).is_none());
    }

    /// Spec 5: hard limits stop the scan with an empty map and a `limit` diagnostic.
    #[test]
    fn hard_limits() {
        // Graph nodes: 10 methods × 10 subclasses is 110 nodes, over a cap lowered to 50 for the test.
        graph::TEST_NODE_CAP.with(|cap| cap.set(50));
        let scanned = scan_owned(&wide_hierarchy(10, 10), PartialConfig::default());
        graph::TEST_NODE_CAP.with(|cap| cap.set(graph::MAX_NODES));
        assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 1, "{:#?}", scanned.report.diagnostics);
        assert!(scanned.report.map.functions.is_empty());
        // The same tree fits under the real cap.
        let scanned = scan_owned(&wide_hierarchy(10, 10), PartialConfig::default());
        assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 0);
        assert!(!scanned.report.map.functions.is_empty());
        // Function-error pairs: 100 methods × 1000 subclasses list about ten million.
        let scanned = scan_owned(&wide_hierarchy(100, 1000), PartialConfig::default());
        assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 1, "{:#?}", scanned.report.diagnostics);
        assert!(scanned.report.map.functions.is_empty());
        // Files: one more than max-files.
        let scanned = scan_files(
            &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER), ("app/other.py", "")],
            PartialConfig { max_files: Some(2), ..PartialConfig::default() },
        );
        assert_eq!(scanned.diagnostics(DiagnosticKind::Limit), 1);
        assert!(scanned.report.map.functions.is_empty());
    }

    /// Spec 5: the thread count is clamped to the number of files and to 64.
    #[test]
    fn thread_count_is_clamped() {
        let config = Config { threads: 1000, ..Config::default() };
        assert_eq!(thread_count(&config, 3), 3);
        assert_eq!(thread_count(&config, 500), MAX_THREADS);
        assert_eq!(thread_count(&Config { threads: 2, ..Config::default() }, 500), 2);
        assert_eq!(thread_count(&config, 0), 1);
    }

    /// A stress case: name, files, the function that must raise `NotFound`.
    type ResolutionCase<'a> = (&'a str, Vec<(&'a str, &'a str)>, &'a str);

    /// Spec 5: name resolution is memoised and cycle-cut; none of these is superlinear in the number of bindings.
    /// Before, the first took O(2^k) for k reassignments (k = 20 did not finish), the second 32^10 evaluations and
    /// the third O(subclasses²) per call site.
    #[test]
    fn resolution_is_not_superlinear() {
        let models = "class Select:\n    def where(self, *conditions) -> \"Select\":\n        return self\n\n    \
                      def run(self):\n        raise NotFound()\n\n\ndef select(entity) -> Select:\n    \
                      return Select()\n\nfrom app.errors import NotFound\n";
        let mut query = String::from("from app.models import select\n\ndef query(f):\n    q = select(f)\n");
        for index in 0..60 {
            query.push_str(&format!("    if f.a{index}:\n        q = q.where(f.c{index})\n"));
        }
        query.push_str("    return q.run()\n");
        let mut fan = String::from("from app.errors import NotFound\n\ndef fan(c):\n    x0 = NotFound\n");
        for level in 1..=10 {
            fan.push_str(&format!("    x{level} = {}\n", vec![format!("x{}", level - 1); 32].join(" or ")));
            fan.push_str(&format!("    x{level} = x{level}\n"));
        }
        fan.push_str("    raise x10()\n");
        let mut subclasses = String::from("from app.base import Base\n");
        for index in 0..2000 {
            subclasses.push_str(&format!("class S{index}(Base):\n    def m(self):\n        return {index}\n"));
        }
        let mut uses = String::from("from app.base import Base\n");
        for index in 0..100 {
            uses.push_str(&format!("def use{index}(x: Base):\n    return x.m()\n"));
        }
        let base = "from app.errors import NotFound\n\nclass Base:\n    def m(self):\n        raise NotFound()\n";
        let cases: [ResolutionCase<'_>; 3] = [
            ("reassignments", vec![("app/models.py", models), ("app/query.py", &query)], "app.query:query"),
            ("alternatives", vec![("app/fan.py", &fan)], "app.fan:fan"),
            (
                "subclasses",
                vec![("app/base.py", base), ("app/subs.py", &subclasses), ("app/uses.py", &uses)],
                "app.uses:use7",
            ),
        ];
        for (name, mut files, key) in cases {
            files.push(("app/errors.py", ERRORS));
            let start = Instant::now();
            let scanned = scan_files(&files, PartialConfig::default());
            let elapsed = start.elapsed();
            assert!(elapsed < Duration::from_secs(2), "{name} took {elapsed:?}");
            scanned.expect(key, &["NotFound"]);
        }
    }

    #[test]
    fn missing_root_yields_an_empty_map() {
        let directory = tempfile::tempdir().unwrap();
        let report = scan(&ScanRequest { root: directory.path().join("missing"), ..ScanRequest::default() });
        assert!(report.map.functions.is_empty());
        assert_eq!(report.diagnostics[0].kind, DiagnosticKind::Io);
    }

    #[test]
    fn an_expired_budget_returns_an_empty_map() {
        let directory = tempfile::tempdir().unwrap();
        let mut files: Vec<(String, String)> = vec![("app/errors.py".into(), ERRORS.into())];
        for index in 0..200 {
            files.push((format!("app/handler{index}.py"), HANDLER.repeat(20)));
        }
        let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
        write_files(directory.path(), &borrowed);
        let request = ScanRequest {
            root: directory.path().to_path_buf(),
            config_file: None,
            overrides: Some(PartialConfig { timeout_ms: Some(1), threads: Some(1), ..PartialConfig::default() }),
        };
        let report = scan(&request);
        assert!(report.map.functions.is_empty());
        assert!(report.diagnostics.iter().any(|item| item.kind == DiagnosticKind::Timeout));
    }

    #[test]
    fn output_is_independent_of_thread_count() {
        let mut files: Vec<(String, String)> = vec![("app/errors.py".into(), ERRORS.into())];
        for index in 0..60 {
            let source = format!(
                "from app.errors import NotFound, Conflict\nfrom fastapi import HTTPException\n\
                 from app import m{next}\n\ndef f{index}(x):\n    if x:\n        raise Conflict()\n    \
                 raise HTTPException(status_code=4{rem:02}, detail='d{rem}')\n\ndef g{index}():\n    m{next}.f{next}(1)\n",
                next = (index + 1) % 60,
                rem = index % 7,
            );
            files.push((format!("app/m{index}.py"), source));
        }
        let borrowed: Vec<(&str, &str)> = files.iter().map(|(path, source)| (path.as_str(), source.as_str())).collect();
        let one = scan_files(&borrowed, PartialConfig { threads: Some(1), ..PartialConfig::default() });
        let eight = scan_files(&borrowed, PartialConfig { threads: Some(8), ..PartialConfig::default() });
        assert_eq!(one.report.map, eight.report.map);
        assert_eq!(one.report.map.to_json(), eight.report.map.to_json());
        assert_eq!(eight.report.stats.threads, 8);
        assert_eq!(one.report.stats.threads, 1);
        assert_eq!(one.report.diagnostics, eight.report.diagnostics);
    }

    /// Spec 3: sorted errors, sorted keys, sorted unique indices, only non-empty sets, inline de-duplication.
    #[test]
    fn output_format() {
        let source = r#"
from fastapi import HTTPException
from app.errors import NotFound, Conflict

def a():
    raise HTTPException(status_code=404, detail="Same")

def b():
    raise HTTPException(404, "Same")

def c(x):
    if x:
        raise Conflict()
    raise NotFound()
    a()

def empty():
    return 1
"#;
        let scanned = scan_default(&[("app/errors.py", ERRORS), ("app/mod.py", source)]);
        let map = &scanned.report.map;
        assert_eq!(map.version, 1);
        let mut sorted = map.errors.clone();
        sorted.sort();
        assert_eq!(map.errors, sorted);
        assert_eq!(map.errors.iter().filter(|entry| entry.name.is_none()).count(), 1);
        for indices in map.functions.values() {
            assert_ne!(indices.len(), 0);
            assert!(indices.windows(2).all(|pair| pair[0] < pair[1]));
        }
        assert!(!map.functions.contains_key("app.mod:empty"));
        scanned.expect("app.mod:c", &["404:Same", "Conflict", "NotFound"]);
        let inline = scanned.entry("404:Same");
        assert_eq!((inline.module.as_ref(), inline.code.as_ref(), inline.bases.len()), (None, None, 0));
        let json: serde_json::Value = serde_json::from_str(&map.to_json()).unwrap();
        assert!(json["functions"]["app.mod:a"].is_array());
        let stats = scanned.report.stats;
        assert_eq!((stats.files, stats.functions, stats.classes), (2, 5, 5));
        assert_eq!(stats.raise_sites, 4);
        assert!(stats.call_sites >= 5 && stats.call_sites_resolved >= 1);
        assert!(stats.bytes > 0 && stats.threads >= 1);
    }

    #[test]
    fn diagnostics_are_capped() {
        let mut diagnostics = Diagnostics::default();
        for index in 0..1000 {
            diagnostics.push(DiagnosticKind::Syntax, None, Some(index), "x".to_owned());
        }
        let items = diagnostics.finish();
        assert_eq!(items.len(), MAX_DIAGNOSTICS);
        assert_eq!(items.last().map(|item| item.kind), Some(DiagnosticKind::Truncated));
    }

    #[test]
    fn configuration_file_is_used() {
        let directory = tempfile::tempdir().unwrap();
        write_files(
            directory.path(),
            &[
                ("app/errors.py", ERRORS),
                ("app/handler.py", HANDLER),
                ("other/x.py", HANDLER),
                ("pyproject.toml", "[tool.errata]\ninclude = [\"app\"]\ncode-style = \"screaming-snake\"\n"),
            ],
        );
        let report = scan(&ScanRequest { root: directory.path().to_path_buf(), ..ScanRequest::default() });
        assert_eq!(report.stats.files, 2);
        let entry = report.map.errors.iter().find(|entry| entry.name.as_deref() == Some("NotFound")).unwrap();
        assert_eq!(entry.code.as_deref(), Some("NOT_FOUND"));
    }

    #[test]
    fn why_explains_a_chain() {
        let directory = tempfile::tempdir().unwrap();
        let api = "from app import handler\n\ndef route():\n    helper()\n\ndef helper():\n    handler.handler()\n";
        write_files(directory.path(), &[("app/errors.py", ERRORS), ("app/handler.py", HANDLER), ("app/api.py", api)]);
        let request = ScanRequest { root: directory.path().to_path_buf(), ..ScanRequest::default() };
        let query = crate::graph::explain::Query { function: "app.api:route".into(), error: Some("NotFound".into()) };
        let (explanation, report) = crate::why(&request, &query);
        assert!(explanation.found);
        assert_eq!(explanation.chains.len(), 1, "{report:#?}");
        let steps: Vec<(&str, u32)> =
            explanation.chains[0].steps.iter().map(|step| (step.function.as_str(), step.line)).collect();
        assert_eq!(steps, [("app.api:route", 4), ("app.api:helper", 7), ("app.handler:handler", 4)]);
        let missing = crate::graph::explain::Query { function: "app.api:nope".into(), error: None };
        assert!(!crate::why(&request, &missing).0.found);
    }
}
