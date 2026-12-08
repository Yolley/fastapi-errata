"""Shared test helpers: fixture locations and a stand-in for the native extension."""

import json
import types
from pathlib import Path
from typing import Any

FIXTURES = Path(__file__).parent / "fixtures"
SAMPLE_MAP = FIXTURES / "sample_map.json"
SAMPLE_ROOT = Path(__file__).parent


class FakeNative(types.ModuleType):
    """Stands in for `fastapi_errata._native`: records calls and returns a canned report."""

    def __init__(self, report: str) -> None:
        super().__init__("fastapi_errata._native")
        self.report = report
        self.scans: list[tuple[str, str | None, str | None]] = []
        self.cli_calls: list[list[str]] = []
        self.cli_status = 0
        self.__version__ = "9.9.9-fake"
        self.FORMAT_VERSION = 1

    def scan(self, root: str, config_file: str | None = None, overrides: str | None = None) -> Any:
        self.scans.append((root, config_file, overrides))
        return self.report

    def cli(self, args: list[str]) -> int:
        self.cli_calls.append(list(args))
        return self.cli_status


def sample_report() -> str:
    return json.dumps({"map": json.loads(SAMPLE_MAP.read_text()), "diagnostics": [], "stats": {"files": 9}})
