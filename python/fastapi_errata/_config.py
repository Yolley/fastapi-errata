"""The few configuration values the Python layer needs before a scan: where the map is, and the scan budget.

The scanner reads the configuration itself; this module only mirrors its file lookup (`crates/errata-core/src/
config_file.rs`) for `output` and `timeout-ms`, and gives up silently: a file it cannot read is one the scanner
reports on, and a missing value falls back to its default.
"""

import os
from pathlib import Path
from typing import Any

#: `output` when nothing configures it (spec §7).
DEFAULT_OUTPUT = "errata.json"
#: `timeout-ms` when nothing configures it (spec §7); `0` disables the budget.
DEFAULT_TIMEOUT_MS = 10_000
#: Configuration files larger than this are not read; a real one is a few hundred bytes.
MAX_CONFIG_BYTES = 1024 * 1024


def _config_path(root: str | os.PathLike[str], config_file: str | os.PathLike[str] | None) -> Path | None:
    if config_file is not None:
        return Path(config_file)
    errata_toml = Path(root) / "errata.toml"
    if errata_toml.is_file():
        return errata_toml
    pyproject = Path(root) / "pyproject.toml"
    return pyproject if pyproject.is_file() else None


def read_config(root: str | os.PathLike[str], config_file: str | os.PathLike[str] | None = None) -> dict[str, Any]:
    """The errata configuration table, looked up as the scanner does; `{}` when there is none or it cannot be read.

    With `config_file`, only that file is read. Otherwise `<root>/errata.toml` wins over `<root>/pyproject.toml`
    whenever it exists, even when it says nothing: the scanner does not merge the two. A file named
    `pyproject.toml` contributes its `[tool.errata]` table, any other file its top level.
    """
    try:
        path = _config_path(root, config_file)
        if path is None:
            return {}
        import tomllib  # noqa: PLC0415 - only needed when a configuration file exists

        with open(path, "rb") as file:
            raw = file.read(MAX_CONFIG_BYTES + 1)
        if len(raw) > MAX_CONFIG_BYTES:
            return {}
        table: Any = tomllib.loads(raw.decode("utf-8"))
        if path.name == "pyproject.toml":
            tool = table.get("tool")
            table = tool.get("errata") if isinstance(tool, dict) else None
        return table if isinstance(table, dict) else {}
    except Exception:  # any failure means "not configured here"; the scanner reports the details
        return {}


def configured_output(config: dict[str, Any]) -> str | None:
    """The `output` setting, when it is a non-empty string."""
    output = config.get("output")
    return output if isinstance(output, str) and output else None


def timeout_ms(overrides: dict[str, Any], config: dict[str, Any]) -> int:
    """The scan budget in milliseconds: the `timeout_ms` override, else `timeout-ms` from `config`, else 10 000.

    A value that is not a non-negative integer is skipped rather than trusted, because the parent's wall-clock
    limit must never be shorter than the budget the scanner will actually use.
    """
    for value in (overrides.get("timeout_ms"), config.get("timeout-ms")):
        if type(value) is int and value >= 0:
            return value
    return DEFAULT_TIMEOUT_MS
