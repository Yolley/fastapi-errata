//! Parallel parse + extract: worker threads pulling file indices, one file analysed at a time.

use std::fs::File;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::time::Instant;

use ruff_python_ast::Mod;
use ruff_python_parser::{Mode, ParseOptions};

use crate::config::Config;
use crate::model::{Diagnostic, DiagnosticKind};
use crate::scan::discover::SourceFile;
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
pub(super) const MAX_THREADS: usize = 64;

#[derive(Debug, Default)]
pub(crate) struct FileOutcome {
    pub(crate) facts: Option<FileFacts>,
    pub(super) diagnostics: Vec<Diagnostic>,
    bytes: u64,
    skipped: bool,
}

#[derive(Debug, Default)]
pub(crate) struct Parsed {
    pub(crate) outcomes: Vec<Option<FileOutcome>>,
    pub(super) threads: u32,
    pub(super) bytes: u64,
    pub(super) skipped: u32,
    pub(super) timed_out: bool,
}

pub(super) fn thread_count(config: &Config, files: usize) -> usize {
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
