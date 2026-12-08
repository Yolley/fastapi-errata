//! The `errata` binary supervises a worker (spec 1, "Process isolation"): a worker that dies costs the map, never
//! the exit status. Uses the debug-only fault hook of `main.rs`, so it runs against the test (debug) binary.
#![allow(clippy::unwrap_used)] // A test crate: a failed setup step should fail the test.

use std::process::Command;

const BINARY: &str = env!("CARGO_BIN_EXE_errata");

fn project() -> tempfile::TempDir {
    let directory = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(directory.path().join("app")).unwrap();
    std::fs::write(
        directory.path().join("app/api.py"),
        "from fastapi import HTTPException\n\ndef route():\n    raise HTTPException(404)\n",
    )
    .unwrap();
    directory
}

fn generate(root: &std::path::Path, fault: Option<&str>, extra: &[&str]) -> std::process::Output {
    let mut command = Command::new(BINARY);
    command.args(["generate", "--root"]).arg(root).args(extra).env_remove("ERRATA_WORKER");
    match fault {
        Some(fault) => command.env("ERRATA_TEST_WORKER_FAULT", fault),
        None => command.env_remove("ERRATA_TEST_WORKER_FAULT"),
    };
    command.output().unwrap()
}

#[test]
fn a_dying_worker_costs_the_map_not_the_exit_status() {
    let directory = project();
    for fault in ["abort", "overflow"] {
        let output = generate(directory.path(), Some(fault), &[]);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(output.status.code(), Some(0), "{fault}: {stderr}");
        assert!(stderr.contains("errata: the scanner process was killed by signal"), "{fault}: {stderr}");
        assert!(!directory.path().join("errata.json").exists());
        let strict = generate(directory.path(), Some(fault), &["--strict"]);
        assert_eq!(strict.status.code(), Some(2), "{fault}");
    }
}

#[test]
fn a_healthy_worker_writes_the_map() {
    let directory = project();
    let output = generate(directory.path(), None, &["--quiet"]);
    assert_eq!(output.status.code(), Some(0), "{}", String::from_utf8_lossy(&output.stderr));
    let map = std::fs::read_to_string(directory.path().join("errata.json")).unwrap();
    assert!(map.contains("\"app.api:route\""), "{map}");
}

#[test]
fn the_worker_variable_runs_the_command_directly() {
    let directory = project();
    // With the variable set, the binary is the worker itself: the fault hook fires in this very process.
    let output = Command::new(BINARY)
        .args(["generate", "--root"])
        .arg(directory.path())
        .env("ERRATA_WORKER", "1")
        .env("ERRATA_TEST_WORKER_FAULT", "abort")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), None, "the worker itself aborts");
    let plain = Command::new(BINARY)
        .args(["generate", "--quiet", "--root"])
        .arg(directory.path())
        .env("ERRATA_WORKER", "1")
        .env_remove("ERRATA_TEST_WORKER_FAULT")
        .output()
        .unwrap();
    assert_eq!(plain.status.code(), Some(0));
    assert!(directory.path().join("errata.json").exists());
}

#[test]
fn a_closed_stderr_does_not_cost_the_map() {
    let directory = project();
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let status =
        Command::new(BINARY).args(["generate", "--root"]).arg(directory.path()).stderr(writer).status().unwrap();
    assert_eq!(status.code(), Some(0));
    assert!(directory.path().join("errata.json").exists());
    let (reader, writer) = std::io::pipe().unwrap();
    drop(reader);
    let status = Command::new(BINARY).args(["generate", "--bogus"]).stderr(writer).status().unwrap();
    assert_eq!(status.code(), Some(0));
}

#[test]
fn the_worker_does_not_inherit_the_environment() {
    let directory = project();
    let output = Command::new(BINARY)
        .args(["generate", "--quiet", "--root"])
        .arg(directory.path())
        .env_remove("ERRATA_WORKER")
        .env("ERRATA_TEST_WORKER_FAULT", "environment")
        .env("DATABASE_URL", "must-not-leak")
        .env("AWS_SECRET_ACCESS_KEY", "must-not-leak")
        .env("LC_ALL", "C")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0));
    let stderr = String::from_utf8_lossy(&output.stderr);
    let line = stderr.lines().find(|line| line.contains("worker environment:")).unwrap();
    assert!(line.contains("ERRATA_WORKER") && line.contains("LC_ALL"), "{line}");
    assert!(!line.contains("DATABASE_URL") && !line.contains("AWS_SECRET_ACCESS_KEY"), "{line}");
    assert!(directory.path().join("errata.json").is_file(), "the map is still written");
}
