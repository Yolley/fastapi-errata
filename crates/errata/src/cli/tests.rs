//! Tests of the command line: exit statuses, `generate` and `why` output, escaping, the temporary output file.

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
    let (explanation, report) = crate::why(&request, &query);
    let text = render_why(&query, &explanation, &report, false);
    assert!(text.contains("404 app.errors:NotFound"), "{text}");
    assert!(text.contains("app.api:route (app/api.py:4) calls"), "{text}");
    assert!(text.contains("app.api:helper (app/api.py:7) raises"), "{text}");
    let missing = Query { function: "app.api:nope".into(), error: None };
    let (explanation, report) = crate::why(&request, &missing);
    assert!(render_why(&missing, &explanation, &report, false).contains("is not in the map"));
    let bad = Query { function: "app.api:route".into(), error: Some("not a pattern".into()) };
    let (explanation, report) = crate::why(&request, &bad);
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
        std::os::unix::fs::symlink(&victim, directory.path().join(format!("errata.json.{}.tmp", std::process::id())))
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
