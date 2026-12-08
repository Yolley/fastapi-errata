import logging
import sys
import types
from collections.abc import Callable
from pathlib import Path

import pytest
from fastapi import FastAPI

import fastapi_errata
from sample_app.main import create_app
from tests_support import FakeNative, sample_report


@pytest.fixture(autouse=True)
def _isolated(monkeypatch: pytest.MonkeyPatch, tmp_path: Path) -> None:
    """No ambient configuration: clean errata variables, and a scratch working directory for `errata.json`."""
    monkeypatch.delenv("ERRATA_MAP", raising=False)
    monkeypatch.delenv("ERRATA_DISABLE", raising=False)
    monkeypatch.chdir(tmp_path)


def _install_native(monkeypatch: pytest.MonkeyPatch, module: types.ModuleType | None) -> None:
    monkeypatch.setitem(sys.modules, "fastapi_errata._native", module)
    if module is None:
        monkeypatch.delattr(fastapi_errata, "_native", raising=False)
    else:
        monkeypatch.setattr(fastapi_errata, "_native", module, raising=False)


@pytest.fixture
def fake_native(monkeypatch: pytest.MonkeyPatch) -> FakeNative:
    native = FakeNative(sample_report())
    _install_native(monkeypatch, native)
    return native


@pytest.fixture
def no_native(monkeypatch: pytest.MonkeyPatch) -> None:
    """Make `import fastapi_errata._native` fail, whether or not the real extension is built."""
    _install_native(monkeypatch, None)


@pytest.fixture
def app() -> FastAPI:
    return create_app()


@pytest.fixture
def app_factory() -> Callable[[], FastAPI]:
    return create_app


@pytest.fixture
def errata_warnings(caplog: pytest.LogCaptureFixture) -> Callable[[], list[str]]:
    caplog.set_level(logging.DEBUG, logger="fastapi_errata")

    def collect() -> list[str]:
        return [
            record.getMessage()
            for record in caplog.records
            if record.name == "fastapi_errata" and record.levelno >= logging.WARNING
        ]

    return collect
