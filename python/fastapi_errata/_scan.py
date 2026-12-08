"""Runtime scans through the native extension, in a child interpreter or in-process.

The extension is imported only when an in-process scan is actually requested.
"""

import importlib
import json
import logging
import os
from types import ModuleType
from typing import Any

from fastapi_errata._config import read_config, timeout_ms
from fastapi_errata._model import ScanResult

logger = logging.getLogger("fastapi_errata")

#: Scanner configuration keys (spec §7), in the snake_case spelling the Python API accepts.
CONFIG_KEYS = frozenset(
    {
        "src",
        "include",
        "exclude",
        "base_classes",
        "status_attrs",
        "detail_attrs",
        "code_attrs",
        "code_style",
        "ignore",
        "call_through",
        "swallowing_decorators",
        "output",
        "threads",
        "max_file_size",
        "max_files",
        "timeout_ms",
    }
)


def import_native() -> ModuleType:
    """The `fastapi_errata._native` extension.

    Raises:
        ImportError: The extension is not built or not importable on this platform.
    """
    return importlib.import_module("fastapi_errata._native")


def overrides_json(overrides: dict[str, Any]) -> str | None:
    """Scanner overrides as the kebab-case JSON object `_native.scan` takes; `None` when there are none.

    Unknown keys are refused here because the scanner ignores them silently, which would turn a typo into a
    configuration that quietly does nothing.

    Raises:
        TypeError: An unknown key, or a value that is not JSON-serialisable.
    """
    if not overrides:
        return None
    unknown = sorted(set(overrides) - CONFIG_KEYS)
    if unknown:
        raise TypeError(f"unknown errata configuration key(s): {', '.join(unknown)}")
    patch: dict[str, Any] = {}
    for key in sorted(overrides):
        value = overrides[key]
        if isinstance(value, os.PathLike):
            value = os.fspath(value)
        elif isinstance(value, (list, tuple)):
            value = [os.fspath(item) if isinstance(item, os.PathLike) else item for item in value]
        patch[key.replace("_", "-")] = value
    try:
        return json.dumps(patch)
    except TypeError as error:
        raise TypeError(f"errata configuration is not JSON-serialisable: {error}") from None


def _scan_in_process(root: str, config_file: str | None, patch: str | None) -> ScanResult:
    from fastapi_errata import _isolate  # noqa: PLC0415 - `subprocess` is not free; pre-generated mode never needs it

    native = import_native()
    text = native.scan(root, config_file, patch)
    _isolate.release_memory()
    if not isinstance(text, str):
        raise ValueError(f"scan report: expected a JSON string, got {type(text).__name__}")
    return ScanResult.from_json(text)


def kill_limit(
    root: str | os.PathLike[str], config_file: str | os.PathLike[str] | None, overrides: dict[str, Any]
) -> float | None:
    """Seconds the parent waits for a scan child: the scan budget plus a margin; `None` when the budget is off."""
    from fastapi_errata import _isolate  # noqa: PLC0415 - `subprocess` is not free; pre-generated mode never needs it

    budget = timeout_ms(overrides, read_config(root, config_file))
    return None if budget == 0 else budget / 1000 + _isolate.KILL_MARGIN_SECONDS


def scan(
    root: str | os.PathLike[str] = ".",
    *,
    config_file: str | os.PathLike[str] | None = None,
    isolate: bool = False,
    **overrides: Any,
) -> ScanResult:
    """Scan the project at `root` and return its error map.

    The configuration is read from `config_file`, else `errata.toml` / `[tool.errata]` in `root`, then overlaid with
    `overrides`: scanner keys in snake_case (`include=["app"]`, `code_style="screaming-snake"`). The scanner itself
    never fails; it reports problems in `ScanResult.diagnostics`.

    With `isolate=True` the scan runs in a child interpreter, so that a crash (a stack overflow, an out-of-memory
    kill) costs the scan and not this process. The child is killed when it outlives the scan budget (`timeout_ms`,
    from the overrides or the configuration file, default 10 s; `0` waits forever) plus a small margin. A child that
    is killed, crashes or prints no report yields an empty map and one `timeout` or `panic` diagnostic naming the
    cause. When no child can be started (no usable `sys.executable`, a frozen or embedded interpreter, a spawn
    error), the scan runs in-process instead.

    Raises:
        ImportError: The native extension is not available.
        TypeError: An unknown or unserialisable override.
        ValueError: The extension returned something that is not a v1 scan report (in-process only).
    """
    patch = overrides_json(overrides)
    root_text = os.fspath(root)
    config_text = None if config_file is None else os.fspath(config_file)
    if isolate:
        from fastapi_errata import _isolate  # noqa: PLC0415 - see `_scan_in_process`

        command = _isolate.child_command(_isolate.SCAN_SCRIPT, root_text, config_text or "", patch or "")
        if command is not None:
            try:
                return _isolate.run_scan(command, kill_limit(root, config_file, overrides))
            except OSError as error:
                logger.debug("errata: cannot start a scanner process (%s); scanning in-process", error)
        else:
            logger.debug("errata: no interpreter or extension file for a scanner process; scanning in-process")
    return _scan_in_process(root_text, config_text, patch)
