"""The native scanner in a child interpreter: a crash, a hang or a memory blow-up there cannot reach this process.

The child is `sys.executable -I -S -c <script> <package dir> <args…>`:

- `-I` (isolated mode: no `PYTHON*` variables, no user site, neither the working directory nor the script directory
  on `sys.path`) and `-S` (no `site`) make the start-up hermetic and cheap: about 9 ms, against 11 ms with `site`.
- The script does not import the `fastapi_errata` package, whose `__init__` costs more than the interpreter start-up. It
  registers a bare package object whose `__path__` is the directory the parent found `fastapi_errata._native` in, so the
  child loads exactly the extension file the parent would have loaded, and nothing else.
- Arguments travel as `argv`, never through a shell, so no path or override needs quoting.
- The child gets a minimal environment (`child_environment`), not this process's: the scanner needs none of the
  application's settings, and compiled third-party code should not be handed its secrets. This narrows what a
  compromised dependency finds by looking at its own environment; it is not a sandbox, since the child still runs
  as the same user, with the same files and network.
"""

import contextlib
import importlib.util
import logging
import os
import re
import signal
import subprocess
import sys
from collections.abc import Sequence

from fastapi_errata._model import ScanResult

logger = logging.getLogger("fastapi_errata")

#: Interpreter flags of the child; see the module docstring.
CHILD_FLAGS: tuple[str, ...] = ("-I", "-S")
#: Added to the scan budget before the child is killed: interpreter start-up and writing the report.
KILL_MARGIN_SECONDS = 2.0
#: Longest excerpt of the child's stderr quoted in a warning.
MAX_EXCERPT = 200

_PRELUDE = (
    "import sys, types\n"
    "package = types.ModuleType('fastapi_errata')\n"
    "package.__path__ = [sys.argv[1]]\n"
    "sys.modules['fastapi_errata'] = package\n"
    "from fastapi_errata import _native\n"
)
#: Child script of a runtime scan: `argv` is `<package dir> <root> <config file or ""> <overrides JSON or "">`.
#: The report goes to stdout as UTF-8 bytes, whatever the child's locale.
SCAN_SCRIPT = _PRELUDE + (
    "root, config_file, overrides = sys.argv[2:5]\n"
    "report = _native.scan(root, config_file or None, overrides or None)\n"
    "sys.stdout.buffer.write(report.encode('utf-8'))\n"
    "sys.stdout.buffer.flush()\n"
)
#: Child script of the command line: `argv` is `<package dir> <cli arguments…>`.
CLI_SCRIPT = _PRELUDE + "sys.exit(_native.cli(sys.argv[2:]))\n"

#: The only variables a child receives. What an interpreter and its shared libraries need to start (loader paths;
#: `SYSTEMROOT` and `PATH` on Windows), where temporary files go, and the locale that decides how paths in `argv`
#: are decoded. Everything else, which is where applications keep credentials, stays in the parent.
CHILD_ENVIRONMENT: frozenset[str] = frozenset(
    {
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
    }
)

_CONTROL = re.compile(r"[\x00-\x1f\x7f-\x9f\u200e\u200f\u202a-\u202e\u2066-\u2069]+")
_ANSI = re.compile(r"\x1b\[[0-?]*[ -/]*[@-~]")
_INTERPRETER_NAMES = ("python", "pypy", "graalpy")


def _interpreter() -> str | None:
    """`sys.executable` when it is a Python interpreter that can be started with `-c`; `None` otherwise.

    An embedded or frozen interpreter (uWSGI, PyInstaller, …) reports its host binary as `sys.executable`, and
    running *that* with Python's flags would start the host again, so only a binary named like an interpreter is
    accepted.
    """
    if getattr(sys, "frozen", False):
        return None
    executable = sys.executable
    if not executable or not os.path.isfile(executable):
        return None
    if not os.path.basename(executable).lower().startswith(_INTERPRETER_NAMES):
        return None
    return executable


def _native_directory() -> str | None:
    """The directory holding the `_native` extension file, found without loading it; `None` if unknown."""
    try:
        spec = importlib.util.find_spec("fastapi_errata._native")
    except (ImportError, ValueError, AttributeError):
        return (
            None  # `fastapi_errata._native` is in `sys.modules` without a spec: a stand-in, not a file a child can load
        )
    origin = getattr(spec, "origin", None)
    if spec is None or not isinstance(origin, str) or not os.path.isfile(origin):
        return None
    return os.path.dirname(os.path.abspath(origin))


def child_command(script: str, *args: str) -> list[str] | None:
    """The child's command line running `script` with `args`, or `None` when no child can run the extension."""
    executable = _interpreter()
    directory = _native_directory() if executable is not None else None
    if executable is None or directory is None:
        return None
    return [executable, *CHILD_FLAGS, "-c", script, directory, *args]


def child_environment() -> dict[str, str]:
    """This process's environment reduced to `CHILD_ENVIRONMENT` (names compared case-insensitively on Windows)."""
    if os.name == "nt":
        return {name: value for name, value in os.environ.items() if name.upper() in CHILD_ENVIRONMENT}
    return {name: value for name, value in os.environ.items() if name in CHILD_ENVIRONMENT}


def excerpt(stderr: bytes) -> str:
    """The first non-empty line of `stderr`, without escape sequences, control or bidi characters, bounded."""
    for line in stderr.decode("utf-8", "replace").splitlines():
        text = _CONTROL.sub(" ", _ANSI.sub("", line)).strip()
        if text:
            return text if len(text) <= MAX_EXCERPT else text[: MAX_EXCERPT - 1] + "…"
    return ""


def describe_status(status: int) -> str:
    """`"killed by signal 11 (SIGSEGV)"` for a negative `returncode`, `"exited with status 3"` otherwise."""
    if status < 0:
        try:
            name = signal.Signals(-status).name
        except ValueError:
            return f"killed by signal {-status}"
        return f"killed by signal {-status} ({name})"
    return f"exited with status {status}"


def _kill(process: "subprocess.Popen[bytes]") -> None:
    """Kill and reap `process`; best effort, never raises."""
    with contextlib.suppress(OSError):
        process.kill()
    # The child is gone or unkillable either way; nothing more can be done about it.
    with contextlib.suppress(Exception):
        process.communicate(timeout=KILL_MARGIN_SECONDS)


def run_scan(command: Sequence[str], limit_seconds: float | None) -> ScanResult:
    """Run a scan child and read its report.

    Returns a result in every case once the child started: a child that is killed at the limit, dies from a
    signal, exits non-zero or prints something that is not a report yields an empty map and one diagnostic
    (`timeout`, else `panic`) whose message names the cause.

    Raises:
        OSError: The child could not be started; the caller falls back to an in-process scan.
    """
    process = subprocess.Popen(  # noqa: S603 - a fixed interpreter and script; arguments are argv, not a shell
        list(command),
        stdin=subprocess.DEVNULL,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        close_fds=True,
        env=child_environment(),
    )
    try:
        stdout, stderr = process.communicate(timeout=limit_seconds)
    except subprocess.TimeoutExpired:
        _kill(process)
        return ScanResult.failed(
            "timeout", f"the scanner process did not finish within {limit_seconds:.1f} s and was killed"
        )
    except BaseException:
        _kill(process)  # interrupted while waiting: do not leave a scanner running behind
        raise
    status = process.returncode
    if status != 0:
        detail = excerpt(stderr)
        return ScanResult.failed(
            "panic", f"the scanner process {describe_status(status)}" + (f": {detail}" if detail else "")
        )
    try:
        return ScanResult.from_json(stdout.decode("utf-8"))
    except ValueError as error:  # UnicodeDecodeError included
        return ScanResult.failed("panic", f"the scanner process did not print a scan report ({error})")


def run_cli(command: Sequence[str]) -> int:
    """Run a command-line child with this process's stdio and return its `returncode`.

    Raises:
        OSError: The child could not be started.
    """
    process = subprocess.Popen(  # noqa: S603 - fixed interpreter and script
        list(command), close_fds=True, env=child_environment()
    )
    try:
        return process.wait()
    except BaseException:
        _kill(process)
        raise


def release_memory() -> None:
    """Return the allocator's free memory to the system after an in-process scan; Linux with glibc only.

    glibc keeps the arenas the scanner's worker threads used (about 12 MiB measured) mapped in the host process
    after they exit; `malloc_trim(0)` gives them back. Best effort and silent: elsewhere there is nothing to do.
    """
    if not sys.platform.startswith("linux"):
        return
    # An optimisation: any failure leaves things as they were.
    with contextlib.suppress(Exception):
        if not os.confstr("CS_GNU_LIBC_VERSION"):
            return  # musl and other libcs have no malloc_trim
        import ctypes  # noqa: PLC0415 - only needed on glibc

        ctypes.CDLL(None).malloc_trim(0)
