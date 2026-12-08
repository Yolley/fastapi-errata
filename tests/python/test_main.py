"""`python -m fastapi_errata` / the `errata` console script."""

import os
import subprocess
import sys
from collections.abc import Callable, Iterator
from pathlib import Path
from typing import Any

import pytest

import fastapi_errata
from fastapi_errata import _isolate
from fastapi_errata.__main__ import main
from tests_support import FakeNative

PYTHON_SOURCE = Path(fastapi_errata.__file__).parent.parent


def test_forwards_arguments_and_status(fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch) -> None:
    fake_native.cli_status = 2
    monkeypatch.setattr(sys, "argv", ["errata", "generate", "--strict", "--root", "app"])
    assert main() == 2
    assert fake_native.cli_calls == [["generate", "--strict", "--root", "app"]]
    fake_native.cli_status = 0
    assert main(["--version"]) == 0
    assert fake_native.cli_calls[-1] == ["--version"]


def test_without_native_prints_one_line_and_exits_zero(no_native: None, capsys: pytest.CaptureFixture[str]) -> None:
    assert main(["generate"]) == 0
    captured = capsys.readouterr()
    assert captured.out == ""
    assert len(captured.err.strip().splitlines()) == 1
    assert "native extension is not available" in captured.err


def test_python_dash_m_without_native(tmp_path: Path) -> None:
    """A real interpreter: block the extension with a `sys.modules` entry set before `fastapi_errata` is imported."""
    code = (
        "import sys, runpy; sys.modules['fastapi_errata._native'] = None; "
        "runpy.run_module('fastapi_errata', run_name='__main__')"
    )
    env = {**os.environ, "PYTHONPATH": str(PYTHON_SOURCE)}
    result = subprocess.run(  # noqa: S603 - fixed arguments
        [sys.executable, "-c", code, "generate", "--strict"],
        capture_output=True,
        text=True,
        env=env,
        cwd=tmp_path,
        check=False,
        timeout=60,
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout == ""
    assert len(result.stderr.strip().splitlines()) == 1


@pytest.fixture
def uncached_version() -> Iterator[None]:
    """`fastapi_errata.__version__` is cached in the module once resolved; start and end without it."""
    vars(fastapi_errata).pop("__version__", None)
    yield
    vars(fastapi_errata).pop("__version__", None)


@pytest.mark.usefixtures("no_native", "uncached_version")
def test_version_without_native() -> None:
    version = fastapi_errata.__version__
    assert isinstance(version, str)
    assert version


@pytest.mark.usefixtures("fake_native", "uncached_version")
def test_version_from_native() -> None:
    assert fastapi_errata.__version__ == "9.9.9-fake"


def test_unknown_attribute() -> None:
    with pytest.raises(AttributeError):
        _ = fastapi_errata.nothing_here  # type: ignore[attr-defined]


def test_import_is_cheap_and_needs_no_native() -> None:
    code = (
        "import sys; sys.modules['fastapi_errata._native'] = None; import fastapi_errata; "
        "assert 'fastapi' not in sys.modules, 'fastapi imported'; "
        "assert 'pydantic' not in sys.modules, 'pydantic imported'; "
        "assert 'subprocess' not in sys.modules, 'subprocess imported'; "
        "fastapi_errata.ErrorMap(); print('ok')"
    )
    env = {**os.environ, "PYTHONPATH": str(PYTHON_SOURCE)}
    result = subprocess.run(  # noqa: S603 - fixed arguments
        [sys.executable, "-c", code], capture_output=True, text=True, env=env, check=False, timeout=60
    )
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == "ok"


# The command line in a child interpreter


@pytest.fixture
def cli_child(monkeypatch: pytest.MonkeyPatch) -> Callable[[str], list[list[str]]]:
    """Make the command-line child run `script` (followed by the CLI arguments) instead of the real bootstrap."""
    commands: list[list[str]] = []

    def use(script: str) -> list[list[str]]:
        def build(_bootstrap: str, *args: str) -> list[str]:
            commands.append([sys.executable, "-c", script, *args])
            return commands[-1]

        monkeypatch.setattr(_isolate, "child_command", build)
        return commands

    return use


@pytest.mark.parametrize("status", [0, 2])
def test_child_status_and_output_pass_through(
    cli_child: Callable[[str], Any], capfd: pytest.CaptureFixture[str], status: int
) -> None:
    commands = cli_child(f"import sys\nprint('map written', sys.argv[1:])\nsys.exit({status})")
    assert main(["generate", "--root", "a b"]) == status
    assert capfd.readouterr().out == "map written ['generate', '--root', 'a b']\n"
    assert len(commands) == 1


@pytest.mark.skipif(sys.platform == "win32", reason="POSIX signals")
@pytest.mark.parametrize(("arguments", "expected"), [(["generate"], 0), (["generate", "--strict"], 2)])
def test_child_killed_by_signal(
    cli_child: Callable[[str], Any], capfd: pytest.CaptureFixture[str], arguments: list[str], expected: int
) -> None:
    cli_child("import os, signal\nos.kill(os.getpid(), signal.SIGSEGV)")
    assert main(arguments) == expected
    (line,) = capfd.readouterr().err.strip().splitlines()
    assert line == "errata: the scanner process killed by signal 11 (SIGSEGV); the run did not complete"


@pytest.mark.parametrize(("arguments", "expected"), [(["generate"], 0), (["--strict", "generate"], 2)])
def test_child_unexpected_status(
    cli_child: Callable[[str], Any], capfd: pytest.CaptureFixture[str], arguments: list[str], expected: int
) -> None:
    cli_child("import sys\nsys.exit(101)")
    assert main(arguments) == expected
    assert (
        capfd.readouterr().err.strip() == "errata: the scanner process exited with status 101; the run did not complete"
    )


def test_spawn_failure_runs_in_process(fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch) -> None:
    monkeypatch.setattr(_isolate, "child_command", lambda *_: ["/nonexistent/python3"])
    fake_native.cli_status = 2
    assert main(["generate", "--strict"]) == 2
    assert fake_native.cli_calls == [["generate", "--strict"]]


class PanicException(BaseException):
    """Stands in for PyO3's `pyo3_runtime.PanicException`, which derives from `BaseException`."""


@pytest.mark.parametrize(("arguments", "expected"), [(["generate"], 0), (["generate", "--strict"], 2)])
def test_in_process_panic_is_caught(
    fake_native: FakeNative, capsys: pytest.CaptureFixture[str], arguments: list[str], expected: int
) -> None:
    def panic(args: list[str]) -> int:
        raise PanicException("index out of bounds")

    fake_native.cli = panic  # type: ignore[method-assign]
    assert main(arguments) == expected
    assert capsys.readouterr().err.strip() == (
        "errata: unexpected failure, the run did not complete (PanicException: index out of bounds)"
    )


@pytest.mark.parametrize("stop", [KeyboardInterrupt, SystemExit])
def test_interrupts_are_not_swallowed(fake_native: FakeNative, stop: type[BaseException]) -> None:
    def interrupted(args: list[str]) -> int:
        raise stop

    fake_native.cli = interrupted  # type: ignore[method-assign]
    with pytest.raises(stop):
        main(["generate"])
