"""Runtime scans in a child interpreter: every way a child can end, without the real extension.

A stand-in child is injected through `_isolate.child_command`; its behaviour is a few lines of Python. The real
bootstrap script is exercised too, against a pure-Python `_native` module in a scratch package directory.
"""

import ctypes
import json
import logging
import os
import signal
import sys
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from fastapi import FastAPI

import fastapi_errata
from fastapi_errata import _isolate, _scan
from tests_support import SAMPLE_MAP, FakeNative, sample_report

Warnings = Callable[[], list[str]]

#: A child that prints the sample report, with its own argv in `stats` so the test can check how arguments travel.
REPORT_CHILD = (
    "import json, sys\n"
    "report = json.loads(sys.argv[1])\n"
    "report['stats'] = {'argv': sys.argv[2:]}\n"
    "sys.stdout.write(json.dumps(report))\n"
)
SEGFAULT_CHILD = "import os, signal\nos.kill(os.getpid(), signal.SIGSEGV)\n"


@pytest.fixture
def child(monkeypatch: pytest.MonkeyPatch) -> Callable[..., list[list[str]]]:
    """Make every scan child run `script` (with the script's own arguments) instead of the real bootstrap."""
    commands: list[list[str]] = []

    def use(script: str, *script_args: str) -> list[list[str]]:
        def build(_bootstrap: str, *args: str) -> list[str]:
            command = [sys.executable, "-c", script, *script_args, *args]
            commands.append(command)
            return command

        monkeypatch.setattr(_isolate, "child_command", build)
        return commands

    return use


def failure(result: fastapi_errata.ScanResult) -> tuple[str, str]:
    assert len(result.map) == 0
    (diagnostic,) = result.diagnostics
    return diagnostic["kind"], diagnostic["message"]


# Outcomes of a child


def test_child_report_is_parsed_and_arguments_arrive_intact(child: Callable[..., Any]) -> None:
    commands = child(REPORT_CHILD, sample_report())
    root = "dir with spaces/'quoted' $HOME;rm -rf"
    result = fastapi_errata.scan(root, config_file="cfg -x.toml", isolate=True, include=["a b"], threads=2)
    assert len(result.map) == 20
    assert result.stats["argv"] == [root, "cfg -x.toml", '{"include": ["a b"], "threads": 2}']
    assert len(commands) == 1


def test_missing_config_and_overrides_travel_as_empty_arguments(child: Callable[..., Any]) -> None:
    child(REPORT_CHILD, sample_report())
    assert fastapi_errata.scan(".", isolate=True).stats["argv"] == [".", "", ""]


def test_garbage_output(child: Callable[..., Any]) -> None:
    child("print('hello, not json')")
    kind, message = failure(fastapi_errata.scan(".", isolate=True))
    assert kind == "panic"
    assert "did not print a scan report" in message


def test_non_report_json_output(child: Callable[..., Any]) -> None:
    child("print('[1, 2]')")
    kind, message = failure(fastapi_errata.scan(".", isolate=True))
    assert kind == "panic"
    assert message.startswith("the scanner process did not print a scan report (scan report: expected a JSON object")


def test_non_zero_exit_quotes_first_stderr_line_sanitised(child: Callable[..., Any]) -> None:
    child(
        "import sys\n"
        "sys.stderr.write('\\n\\x1b[31mthread panicked\\x07 at\\u202e lib.rs\\nsecond line\\n')\n"
        "sys.exit(3)"
    )
    kind, message = failure(fastapi_errata.scan(".", isolate=True))
    assert kind == "panic"
    assert message == "the scanner process exited with status 3: thread panicked  at  lib.rs"


def test_non_zero_exit_with_a_report_is_still_a_failure(child: Callable[..., Any]) -> None:
    child("import sys\nsys.stdout.write(sys.argv[1])\nsys.exit(1)", sample_report())
    _, message = failure(fastapi_errata.scan(".", isolate=True))
    assert message == "the scanner process exited with status 1"


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX signals")
def test_death_by_signal(child: Callable[..., Any]) -> None:
    child(SEGFAULT_CHILD)
    kind, message = failure(fastapi_errata.scan(".", isolate=True))
    assert kind == "panic"
    assert message.startswith(f"the scanner process killed by signal {int(signal.SIGSEGV)} (SIGSEGV)")


def test_child_outliving_the_budget_is_killed(child: Callable[..., Any], monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(_isolate, "KILL_MARGIN_SECONDS", 0.3)
    child("import time\ntime.sleep(60)")
    started = time.monotonic()
    kind, message = failure(fastapi_errata.scan(".", isolate=True, timeout_ms=200))
    elapsed = time.monotonic() - started
    assert kind == "timeout"
    assert "did not finish within 0.5 s and was killed" in message
    assert elapsed < 5, elapsed


def test_spawn_failure_falls_back_to_in_process(
    fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch, caplog: pytest.LogCaptureFixture
) -> None:
    caplog.set_level(logging.DEBUG, logger="fastapi_errata")
    monkeypatch.setattr(_isolate, "child_command", lambda *_: [str(Path("/nonexistent/python3"))])
    result = fastapi_errata.scan("/srv/app", isolate=True)
    assert len(result.map) == 20
    assert fake_native.scans == [("/srv/app", None, None)]
    debug = [record for record in caplog.records if record.levelno == logging.DEBUG]
    assert len(debug) == 1
    assert "cannot start a scanner process" in debug[0].getMessage()


def test_no_child_command_falls_back_to_in_process(fake_native: FakeNative) -> None:
    # The fake extension has no file a child could load, so no command can be built for it.
    assert _isolate.child_command(_isolate.SCAN_SCRIPT, ".", "", "") is None
    assert len(fastapi_errata.scan(".", isolate=True).map) == 20
    assert len(fake_native.scans) == 1


def test_isolate_false_never_starts_a_child(fake_native: FakeNative, child: Callable[..., Any]) -> None:
    commands = child(SEGFAULT_CHILD)
    assert len(fastapi_errata.scan(".").map) == 20
    assert commands == []


# The real bootstrap, against a pure-Python stand-in for the extension


@pytest.fixture
def scratch_package(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> Path:
    """A directory holding `_native.py`, found by the real child command instead of the extension."""
    package = tmp_path / "pkg"
    package.mkdir()
    monkeypatch.setattr(_isolate, "_native_directory", lambda: str(package))
    return package


def test_real_bootstrap_flags_and_report(scratch_package: Path) -> None:
    (scratch_package / "_native.py").write_text(
        "import json, sys\n"
        "def scan(root, config_file, overrides):\n"
        f"    report = json.loads({sample_report()!r})\n"
        "    report['stats'] = {'args': [root, config_file, overrides], 'flags': [sys.flags.isolated,"
        " sys.flags.no_site], 'errata': sorted(name for name in sys.modules if name.startswith('fastapi_errata')),"
        " 'fastapi': 'fastapi' in sys.modules, 'text': 'D\\u00e9tail \\u2713'}\n"
        "    return json.dumps(report, ensure_ascii=False)\n"
    )
    command = _isolate.child_command(_isolate.SCAN_SCRIPT, "root", "", '{"threads": 1}')
    assert command is not None
    assert command[:4] == [sys.executable, "-I", "-S", "-c"]
    result = _isolate.run_scan(command, 30)
    assert len(result.map) == 20
    assert result.stats == {
        "args": ["root", None, '{"threads": 1}'],
        "flags": [1, 1],
        "errata": ["fastapi_errata", "fastapi_errata._native"],  # the package __init__ is never imported in the child
        "fastapi": False,
        "text": "Détail ✓",  # UTF-8 on the pipe, whatever the child's locale
    }


def test_real_bootstrap_does_not_inherit_stdin_or_environment_flags(
    scratch_package: Path, monkeypatch: pytest.MonkeyPatch
) -> None:
    (scratch_package / "_native.py").write_text(
        "import json, os, sys\n"
        "def scan(root, config_file, overrides):\n"
        f"    report = json.loads({sample_report()!r})\n"
        "    report['stats'] = {'stdin': sys.stdin.read() if sys.stdin else None, 'path': sys.path}\n"
        "    return json.dumps(report)\n"
    )
    monkeypatch.setenv("PYTHONPATH", "/injected")
    command = _isolate.child_command(_isolate.SCAN_SCRIPT, ".", "", "")
    assert command is not None
    result = _isolate.run_scan(command, 30)
    assert result.stats["stdin"] == ""
    assert "/injected" not in result.stats["path"]


ENVIRONMENT_CHILD = (
    "import json, os, sys\n"
    "report = json.loads(sys.argv[1])\n"
    "report['stats'] = {'environment': sorted(os.environ)}\n"
    "sys.stdout.write(json.dumps(report))\n"
)


def test_scan_child_gets_a_minimal_environment(child: Callable[..., Any], monkeypatch: pytest.MonkeyPatch) -> None:
    """Credentials live in the application's environment; compiled third-party code is not handed them."""
    for name in ("DATABASE_URL", "AWS_SECRET_ACCESS_KEY", "AWS_WEB_IDENTITY_TOKEN_FILE", "SECRET_KEY", "HOME"):
        monkeypatch.setenv(name, "must-not-leak")
    monkeypatch.setenv("LC_ALL", "C.UTF-8")
    monkeypatch.setenv("TMPDIR", os.environ.get("TMPDIR", "/tmp"))
    child(ENVIRONMENT_CHILD, sample_report())
    seen = set(fastapi_errata.scan("root", isolate=True).stats["environment"])
    assert {"LC_ALL", "TMPDIR"} <= seen
    # The interpreter may add variables of its own (macOS sets `__CF_USER_TEXT_ENCODING`); nothing of ours leaks.
    assert {name for name in seen if not name.startswith("__")} <= _isolate.CHILD_ENVIRONMENT


def test_child_environment_keeps_only_the_allowlist(monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("PAYMENT_API_SECRET", "must-not-leak")
    monkeypatch.setenv("LD_LIBRARY_PATH", "/opt/python/lib")
    environment = _isolate.child_environment()
    assert environment["LD_LIBRARY_PATH"] == "/opt/python/lib"
    assert set(environment) <= _isolate.CHILD_ENVIRONMENT
    assert "must-not-leak" not in environment.values()


def test_cli_child_gets_a_minimal_environment(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setenv("REGISTRY_PASSWORD", "must-not-leak")
    seen = tmp_path / "environment.json"
    script = "import json, os, sys\njson.dump(sorted(os.environ), open(sys.argv[1], 'w'))\n"
    assert _isolate.run_cli([sys.executable, "-c", script, str(seen)]) == 0
    names = set(json.loads(seen.read_text()))
    assert "REGISTRY_PASSWORD" not in names
    assert {name for name in names if not name.startswith("__")} <= _isolate.CHILD_ENVIRONMENT


def test_real_bootstrap_with_extension_missing(scratch_package: Path) -> None:
    command = _isolate.child_command(_isolate.SCAN_SCRIPT, ".", "", "")
    assert command is not None
    kind, message = failure(_isolate.run_scan(command, 30))
    assert kind == "panic"
    assert "exited with status 1" in message


# Choosing the interpreter


@pytest.mark.parametrize(
    ("executable", "frozen", "usable"),
    [
        (sys.executable, False, True),
        ("", False, False),
        ("/nonexistent/python3", False, False),
        (sys.executable, True, False),
    ],
)
def test_interpreter_choice(monkeypatch: pytest.MonkeyPatch, executable: str, frozen: bool, usable: bool) -> None:
    monkeypatch.setattr(sys, "executable", executable)
    if frozen:
        monkeypatch.setattr(sys, "frozen", True, raising=False)
    assert (_isolate._interpreter() is not None) is usable


def test_embedding_host_binary_is_not_an_interpreter(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    host = tmp_path / "uwsgi"
    host.write_text("")
    monkeypatch.setattr(sys, "executable", str(host))
    assert _isolate._interpreter() is None


def test_kill_limit(tmp_path: Path) -> None:
    assert _scan.kill_limit(tmp_path, None, {}) == 10 + _isolate.KILL_MARGIN_SECONDS
    assert _scan.kill_limit(tmp_path, None, {"timeout_ms": 0}) is None
    assert _scan.kill_limit(tmp_path, None, {"timeout_ms": 1500}) == 1.5 + _isolate.KILL_MARGIN_SECONDS
    (tmp_path / "errata.toml").write_text("timeout-ms = 60000\n")
    assert _scan.kill_limit(tmp_path, None, {}) == 60 + _isolate.KILL_MARGIN_SECONDS
    assert _scan.kill_limit(tmp_path, None, {"timeout_ms": 100}) == 0.1 + _isolate.KILL_MARGIN_SECONDS
    (tmp_path / "errata.toml").write_text("timeout-ms = 'soon'\n")
    assert _scan.kill_limit(tmp_path, None, {}) == 10 + _isolate.KILL_MARGIN_SECONDS


# Through setup


def test_setup_isolates_by_default(app: FastAPI, child: Callable[..., Any], errata_warnings: Warnings) -> None:
    commands = child(REPORT_CHILD, json.dumps({"map": json.loads(SAMPLE_MAP.read_text()), "diagnostics": []}))
    fastapi_errata.setup(app, mode="runtime")
    assert "404" in app.openapi()["paths"]["/listings/{listing_id}"]["get"]["responses"]
    assert len(commands) == 1
    assert errata_warnings() == []


def test_setup_isolate_false_scans_in_process(app: FastAPI, fake_native: FakeNative, child: Callable[..., Any]) -> None:
    commands = child(SEGFAULT_CHILD)
    fastapi_errata.setup(app, mode="runtime", isolate=False)
    assert "404" in app.openapi()["paths"]["/listings/{listing_id}"]["get"]["responses"]
    assert commands == []
    assert len(fake_native.scans) == 1


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX signals")
def test_setup_with_crashing_child_warns_once_and_leaves_schema_untouched(
    app_factory: Callable[[], FastAPI], child: Callable[..., Any], errata_warnings: Warnings
) -> None:
    child(SEGFAULT_CHILD)
    app = app_factory()
    fastapi_errata.setup(app, mode="runtime", root=".")
    assert app.openapi() == app_factory().openapi()
    (warning,) = errata_warnings()
    assert "runtime scan of" in warning
    assert "panic: 1" in warning
    assert "killed by signal" in warning
    assert "SIGSEGV" in warning


# Memory release after an in-process scan


def test_in_process_scan_releases_memory(fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch) -> None:
    calls: list[int] = []
    monkeypatch.setattr(_isolate, "release_memory", lambda: calls.append(1))
    fastapi_errata.scan(".")
    assert calls == [1]


class _FakeLibc:
    def __init__(self, fail: bool) -> None:
        self.fail = fail
        self.trimmed: list[int] = []

    def malloc_trim(self, pad: int) -> int:
        if self.fail:
            raise OSError("no")
        self.trimmed.append(pad)
        return 1


@pytest.mark.parametrize("fail", [False, True])
def test_release_memory_on_glibc(monkeypatch: pytest.MonkeyPatch, fail: bool) -> None:
    libc = _FakeLibc(fail)
    monkeypatch.setattr(sys, "platform", "linux")
    monkeypatch.setattr(os, "confstr", lambda name: "glibc 2.39", raising=False)
    monkeypatch.setattr(ctypes, "CDLL", lambda name: libc)
    _isolate.release_memory()
    assert libc.trimmed == ([] if fail else [0])


def test_release_memory_elsewhere_does_nothing(monkeypatch: pytest.MonkeyPatch) -> None:
    def forbidden(name: Any) -> Any:
        raise AssertionError("must not load a C library")

    monkeypatch.setattr(ctypes, "CDLL", forbidden)
    monkeypatch.setattr(sys, "platform", "darwin")
    _isolate.release_memory()
    monkeypatch.setattr(sys, "platform", "linux")
    monkeypatch.setattr(os, "confstr", lambda name: None, raising=False)  # musl
    _isolate.release_memory()


def test_excerpt_is_bounded() -> None:
    text = _isolate.excerpt(b"x" * 10_000)
    assert len(text) == _isolate.MAX_EXCERPT
    assert _isolate.excerpt(b"\n \n\xff\xfe bad bytes") == "�� bad bytes"
    assert _isolate.excerpt(b"") == ""


def test_describe_status() -> None:
    assert _isolate.describe_status(3) == "exited with status 3"
    assert _isolate.describe_status(-9) == "killed by signal 9 (SIGKILL)"
    assert _isolate.describe_status(-250) == "killed by signal 250"
