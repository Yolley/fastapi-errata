//! The scan pipeline: discover → parse + extract (parallel) → link → propagate → emit.
//!
//! Parsing runs only on scoped worker threads with an explicit stack size, pulling file indices from an atomic
//! counter; the calling thread never parses. Each worker reuses its read buffer and line index, drops a file's
//! AST before taking the next file, analyses every file under `catch_unwind`, and checks the deadline between
//! files. Results are placed by file index, so nothing downstream depends on thread count or completion order.
//!
//! Every later stage checks the time budget inside its input-dependent loops ([`Budget`]) and stops at a hard
//! limit (files, graph nodes and edges, propagation memory) with an empty map and a `limit` diagnostic.

mod parse;

use std::cell::Cell;
use std::path::Path;
use std::time::{Duration, Instant};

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
use crate::scan::discover;
use crate::scan::facts::FileFacts;

pub(crate) use parse::parse_all;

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

#[cfg(test)]
#[allow(clippy::format_push_string)] // Generated test sources.
mod tests;
