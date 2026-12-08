//! `errata` binary: a supervisor over [`errata::cli::run`].
//!
//! A stack overflow or an out-of-memory kill cannot be caught in-process, so `generate` and `why` run in a worker:
//! this same executable, re-executed with [`errata::cli::WORKER_ENV`] set (spec 1, "Process isolation"). The
//! supervisor waits for it and maps the outcome: a normal exit is the exit status; a worker killed by a signal or
//! ending with an unexpected status is one line on stderr and status `0` (`2` under `--strict`). When no worker
//! can be started, the command runs in-process. With [`errata::cli::WORKER_ENV`] set, the binary is the worker and
//! behaves exactly like [`errata::cli::run`].
//!
//! The worker gets a minimal environment ([`WORKER_ENVIRONMENT`]), not the supervisor's: the scanner needs none of
//! the build's settings, and third-party code compiled into it should not be handed the secrets a build or an
//! entrypoint keeps there. That narrows what a compromised dependency finds in its own environment; it is not a
//! sandbox, since the worker still runs as the same user with the same files and network.
//!
//! The supervision lives here and not in [`errata::cli::run`], which the Python console script also calls from
//! inside an interpreter that is itself supervised.

use std::ffi::OsString;
use std::process::{Command, ExitCode, ExitStatus};

use errata::cli::{STRICT_FAILURE, WORKER_ENV};

/// The only variables a worker inherits: what a dynamically linked binary needs to start, where temporary files
/// go, and the locale. The same list as `CHILD_ENVIRONMENT` in `python/fastapi_errata/_isolate.py`.
const WORKER_ENVIRONMENT: &[&str] = &[
    "DYLD_FALLBACK_LIBRARY_PATH",
    "DYLD_FRAMEWORK_PATH",
    "DYLD_LIBRARY_PATH",
    "LANG",
    "LC_ALL",
    "LC_CTYPE",
    "LD_LIBRARY_PATH",
    "PATH",
    "SYSTEMROOT",
    "TEMP",
    "TMP",
    "TMPDIR",
];

/// The worker command: this executable, the same arguments, and nothing of the environment but the allowlist.
fn worker(executable: std::path::PathBuf, args: &[OsString]) -> Command {
    let mut command = Command::new(executable);
    command.args(args).env_clear();
    let inherited = WORKER_ENVIRONMENT.iter().copied();
    // The fault hook only exists in debug builds, and so does its variable.
    #[cfg(debug_assertions)]
    let inherited = inherited.chain(std::iter::once("ERRATA_TEST_WORKER_FAULT"));
    for name in inherited {
        if let Some(value) = std::env::var_os(name) {
            command.env(name, value);
        }
    }
    command.env(WORKER_ENV, "1");
    command
}

fn main() -> ExitCode {
    let args: Vec<OsString> = std::env::args_os().skip(1).collect();
    if std::env::var_os(WORKER_ENV).is_some() {
        #[cfg(debug_assertions)]
        test_fault();
        return ExitCode::from(errata::cli::run(args));
    }
    if !errata::cli::runs_a_scan(&args) {
        return ExitCode::from(errata::cli::run(args));
    }
    let strict = errata::cli::is_strict(&args);
    let finished = std::env::current_exe().and_then(|executable| worker(executable, &args).status());
    match finished {
        Ok(status) => ExitCode::from(outcome(status, strict)),
        // No worker: the scan still runs, without the isolation.
        Err(_) => ExitCode::from(errata::cli::run(args)),
    }
}

/// The supervisor's exit status for a finished worker.
fn outcome(status: ExitStatus, strict: bool) -> u8 {
    match status.code() {
        Some(0) => 0,
        Some(code) if code == i32::from(STRICT_FAILURE) => STRICT_FAILURE,
        other => {
            let how = match other {
                Some(code) => format!("exited with status {code}"),
                None => signal_description(status),
            };
            errata::cli::print_error(&format!("errata: the scanner process {how}; no map was written\n"));
            if strict { STRICT_FAILURE } else { 0 }
        }
    }
}

#[cfg(unix)]
fn signal_description(status: ExitStatus) -> String {
    use std::os::unix::process::ExitStatusExt;
    status.signal().map_or_else(|| "ended abnormally".to_owned(), |signal| format!("was killed by signal {signal}"))
}

#[cfg(not(unix))]
fn signal_description(_status: ExitStatus) -> String {
    "ended abnormally".to_owned()
}

/// Test hook, compiled into debug builds only (release builds cannot contain it): `ERRATA_TEST_WORKER_FAULT`
/// makes a worker die the way a hostile input would, so the supervisor can be tested. `abort` aborts, `overflow`
/// overflows the stack for real, `environment` prints the names of the variables the worker received.
#[cfg(debug_assertions)]
fn test_fault() {
    match std::env::var("ERRATA_TEST_WORKER_FAULT").as_deref() {
        Ok("abort") => std::process::abort(),
        Ok("overflow") => {
            let _ = std::hint::black_box(recurse(std::hint::black_box(1)));
        }
        // Lets a test see what the worker inherited.
        Ok("environment") => {
            let mut names: Vec<String> =
                std::env::vars_os().map(|(name, _)| name.to_string_lossy().into_owned()).collect();
            names.sort();
            errata::cli::print_error(&format!("worker environment: {}\n", names.join(" ")));
        }
        _ => {}
    }
}

#[cfg(debug_assertions)]
#[inline(never)]
fn recurse(depth: u64) -> u64 {
    let frame = std::hint::black_box([depth; 64]);
    if std::hint::black_box(depth) == u64::MAX {
        return frame[0];
    }
    recurse(depth + 1).wrapping_add(frame[0])
}
