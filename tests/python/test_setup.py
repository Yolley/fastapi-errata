"""`setup`: map sources, modes, the never-fail contract and the once-per-schema wrapper."""

import copy
import gc
import json
import logging
import shutil
import threading
import time
from collections.abc import Callable
from pathlib import Path
from typing import Any

import pytest
from fastapi import FastAPI
from fastapi.openapi.utils import get_openapi
from fastapi.testclient import TestClient

import fastapi_errata
from fastapi_errata import ErrorMap, _patch, _setup
from tests_support import SAMPLE_MAP, FakeNative

Warnings = Callable[[], list[str]]


def is_documented(schema: dict[str, Any]) -> bool:
    return "404" in schema["paths"]["/listings/{listing_id}"]["get"]["responses"]


def pristine(app_factory: Callable[[], FastAPI]) -> dict[str, Any]:
    return app_factory().openapi()


# Map sources and modes


def test_prebuilt_argument(app: FastAPI, no_native: None, errata_warnings: Warnings) -> None:
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    assert is_documented(app.openapi())
    assert errata_warnings() == []


def test_auto_uses_errata_json_in_root(app: FastAPI, tmp_path: Path, no_native: None) -> None:
    root = tmp_path / "project"
    root.mkdir()
    shutil.copy(SAMPLE_MAP, root / "errata.json")
    fastapi_errata.setup(app, root=root)
    assert is_documented(app.openapi())


def test_auto_uses_errata_json_in_working_directory(app: FastAPI, tmp_path: Path, no_native: None) -> None:
    shutil.copy(SAMPLE_MAP, tmp_path / "errata.json")  # tmp_path is the working directory
    fastapi_errata.setup(app)
    assert is_documented(app.openapi())


def test_output_override_names_the_default_map(app: FastAPI, tmp_path: Path, no_native: None) -> None:
    shutil.copy(SAMPLE_MAP, tmp_path / "map.json")
    fastapi_errata.setup(app, output="map.json")
    assert is_documented(app.openapi())


def test_environment_map_location(
    app: FastAPI, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, no_native: None
) -> None:
    shutil.copy(SAMPLE_MAP, tmp_path / "from-env.json")
    monkeypatch.setenv("ERRATA_MAP", str(tmp_path / "from-env.json"))
    fastapi_errata.setup(app)
    assert is_documented(app.openapi())


def test_prebuilt_argument_wins_over_environment(
    app: FastAPI, tmp_path: Path, monkeypatch: pytest.MonkeyPatch, no_native: None, errata_warnings: Warnings
) -> None:
    monkeypatch.setenv("ERRATA_MAP", str(tmp_path / "absent.json"))
    fastapi_errata.setup(app, mode="prebuilt", prebuilt=SAMPLE_MAP)
    assert is_documented(app.openapi())
    assert errata_warnings() == []


def test_auto_falls_back_to_runtime_scan(app: FastAPI, fake_native: FakeNative, errata_warnings: Warnings) -> None:
    fastapi_errata.setup(app, root="/srv/app", include=["sample_app"], code_style="screaming-snake", threads=2)
    assert fake_native.scans == []  # nothing happens before the first schema request
    assert is_documented(app.openapi())
    assert len(fake_native.scans) == 1
    root, config_file, overrides = fake_native.scans[0]
    assert (root, config_file) == ("/srv/app", None)
    assert json.loads(overrides or "") == {"code-style": "screaming-snake", "include": ["sample_app"], "threads": 2}
    assert errata_warnings() == []


def test_runtime_mode_ignores_existing_file(
    app: FastAPI, tmp_path: Path, fake_native: FakeNative, errata_warnings: Warnings
) -> None:
    shutil.copy(SAMPLE_MAP, tmp_path / "errata.json")
    fastapi_errata.setup(app, mode="runtime", config_file=tmp_path / "errata.toml")
    assert is_documented(app.openapi())
    assert fake_native.scans == [(".", str(tmp_path / "errata.toml"), None)]


def test_prebuilt_mode_never_scans(app: FastAPI, fake_native: FakeNative, errata_warnings: Warnings) -> None:
    fastapi_errata.setup(app, mode="prebuilt")
    schema = app.openapi()
    assert not is_documented(schema)
    assert fake_native.scans == []
    assert len(errata_warnings()) == 1
    assert "no pre-generated map" in errata_warnings()[0]


def test_auto_with_nothing_available(
    app_factory: Callable[[], FastAPI], no_native: None, errata_warnings: Warnings
) -> None:
    app = app_factory()
    fastapi_errata.setup(app)
    assert app.openapi() == pristine(app_factory)
    (warning,) = errata_warnings()
    assert "no pre-generated map" in warning
    assert "native extension is not available" in warning


@pytest.mark.parametrize("value", ["1", "true", "yes", "anything"])
def test_disabled_by_environment(
    app: FastAPI, fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch, value: str
) -> None:
    monkeypatch.setenv("ERRATA_DISABLE", value)
    original = app.openapi
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    assert app.openapi == original
    assert not is_documented(app.openapi())


@pytest.mark.parametrize("value", ["", "0", "false", "No", "off"])
def test_falsy_disable_values_do_not_disable(app: FastAPI, monkeypatch: pytest.MonkeyPatch, value: str) -> None:
    monkeypatch.setenv("ERRATA_DISABLE", value)
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    assert is_documented(app.openapi())


def test_mode_off(app: FastAPI, fake_native: FakeNative) -> None:
    original = app.openapi
    fastapi_errata.setup(app, mode="off", prebuilt=SAMPLE_MAP)
    assert app.openapi == original
    app.openapi()
    assert fake_native.scans == []


# Broken inputs: one warning, untouched schema


def write_map(path: Path, mutate: Callable[[dict[str, Any]], Any]) -> Path:
    data = json.loads(SAMPLE_MAP.read_text())
    mutate(data)
    path.write_text(json.dumps(data))
    return path


@pytest.mark.parametrize(
    ("make", "message"),
    [
        (lambda p: write_map(p, lambda d: d.update(version=2)), "format version 2"),
        (lambda p: p.write_text("{truncated") and p, "not valid JSON"),
        (lambda p: write_map(p, lambda d: d.update(errors="nope")), "must be a list"),
        (lambda p: p.mkdir() or p, "cannot use the pre-generated map"),
        (lambda p: p, "no pre-generated map"),
    ],
    ids=["version", "corrupt", "malformed", "unreadable", "missing"],
)
def test_bad_map_file_in_prebuilt_mode(
    app_factory: Callable[[], FastAPI],
    tmp_path: Path,
    no_native: None,
    errata_warnings: Warnings,
    make: Callable[[Path], Any],
    message: str,
) -> None:
    path = tmp_path / "errata.json"
    make(path)
    app = app_factory()
    fastapi_errata.setup(app, mode="prebuilt", prebuilt=path)
    assert app.openapi() == pristine(app_factory)
    (warning,) = errata_warnings()
    assert message in warning


def test_bad_map_file_in_auto_mode_falls_back_to_scan_and_says_so(
    app: FastAPI, tmp_path: Path, fake_native: FakeNative, errata_warnings: Warnings
) -> None:
    write_map(tmp_path / "errata.json", lambda d: d.update(version=99))
    fastapi_errata.setup(app)
    assert is_documented(app.openapi())
    assert len(fake_native.scans) == 1
    (warning,) = errata_warnings()
    assert "format version 99" in warning
    assert "runtime scan instead" in warning


def test_corrupt_index_in_map(app_factory: Callable[[], FastAPI], tmp_path: Path, errata_warnings: Warnings) -> None:
    path = write_map(
        tmp_path / "errata.json", lambda d: d["functions"].update({"sample_app.main:oauth_callback": [42]})
    )
    app = app_factory()
    fastapi_errata.setup(app, prebuilt=path)
    assert app.openapi() == pristine(app_factory)
    (warning,) = errata_warnings()
    assert "ValueError" in warning
    assert "42" in warning


@pytest.mark.parametrize(
    "report",
    ["", "garbage", "[]", '{"map": {"version": 7}}', '{"map": null, "diagnostics": []}', None, 42],
)
def test_native_returning_garbage(
    app_factory: Callable[[], FastAPI], fake_native: FakeNative, errata_warnings: Warnings, report: Any
) -> None:
    fake_native.report = report
    app = app_factory()
    fastapi_errata.setup(app, mode="runtime")
    assert app.openapi() == pristine(app_factory)
    (warning,) = errata_warnings()
    assert "runtime scan failed" in warning


def test_native_raising(app_factory: Callable[[], FastAPI], fake_native: FakeNative, errata_warnings: Warnings) -> None:
    def explode(*args: Any) -> str:
        raise RuntimeError("scanner exploded")

    fake_native.scan = explode  # type: ignore[method-assign]
    app = app_factory()
    fastapi_errata.setup(app, mode="runtime")
    assert app.openapi() == pristine(app_factory)
    (warning,) = errata_warnings()
    assert "RuntimeError: scanner exploded" in warning


def test_exception_inside_join(
    app_factory: Callable[[], FastAPI], monkeypatch: pytest.MonkeyPatch, errata_warnings: Warnings
) -> None:
    calls = 0

    def flaky(call: Any) -> list[str]:
        nonlocal calls
        calls += 1
        if calls == 12:  # several operations in
            raise KeyError("boom")
        return original(call)

    original = _patch.callable_keys
    monkeypatch.setattr(_patch, "callable_keys", flaky)
    app = app_factory()
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    assert app.openapi() == pristine(app_factory)
    (warning,) = errata_warnings()
    assert "KeyError" in warning


def test_failure_is_not_retried_for_the_same_schema(
    app: FastAPI, no_native: None, monkeypatch: pytest.MonkeyPatch, errata_warnings: Warnings
) -> None:
    attempts = 0
    real_load = _setup.load

    def counting_load(path: Any) -> Any:
        nonlocal attempts
        attempts += 1
        return real_load(path)

    monkeypatch.setattr(_setup, "load", counting_load)
    fastapi_errata.setup(app, mode="prebuilt", prebuilt="absent.json")
    for _ in range(5):
        app.openapi()
    assert attempts == 1
    assert len(errata_warnings()) == 1
    # A new schema object is a new attempt, but the same cause is not logged again.
    app.openapi_schema = None
    app.openapi()
    assert attempts == 2
    assert len(errata_warnings()) == 1


@pytest.mark.parametrize(
    ("options", "message"),
    [
        ({"mode": "sometimes"}, "mode must be one of"),
        ({"on_conflict": "overwrite"}, "on_conflict must be one of"),
        ({"inclde": ["app"]}, "unknown errata configuration key(s): inclde"),
        ({"include": {1, 2}}, "not JSON-serialisable"),
    ],
)
def test_bad_options_warn_and_leave_app_alone(
    app: FastAPI, errata_warnings: Warnings, options: dict[str, Any], message: str
) -> None:
    original = app.openapi
    fastapi_errata.setup(app, **options)
    assert app.openapi == original
    (warning,) = errata_warnings()
    assert message in warning


def test_invalid_ignore_pattern_is_logged_once(app: FastAPI, errata_warnings: Warnings) -> None:
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP, ignore=["4o4", "ListingNotFound"])
    app.openapi()
    app.openapi_schema = None
    schema = app.openapi()
    assert len(errata_warnings()) == 1
    assert "ListingNotFound" not in json.dumps(schema["paths"])


@pytest.mark.parametrize("app_like", [object(), None, 42, type("NoOpenapi", (), {"routes": []})()])
def test_setup_never_raises_on_non_apps(app_like: Any, errata_warnings: Warnings) -> None:
    fastapi_errata.setup(app_like)
    assert len(errata_warnings()) == 1


# The wrapper


def test_setup_does_nothing_before_the_first_schema_request(app: FastAPI, fake_native: FakeNative) -> None:
    fastapi_errata.setup(app)
    assert app.openapi_schema is None
    assert fake_native.scans == []


def test_schema_is_documented_once(app: FastAPI, fake_native: FakeNative) -> None:
    fastapi_errata.setup(app, mode="runtime")
    first = app.openapi()
    snapshot = json.dumps(first)
    second = app.openapi()
    assert second is first
    assert json.dumps(second) == snapshot
    assert len(fake_native.scans) == 1


def test_setup_after_first_schema_request(app: FastAPI, no_native: None) -> None:
    schema = app.openapi()
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    assert not is_documented(schema)
    assert app.openapi() is schema
    assert is_documented(schema)


def test_setup_twice_documents_once_with_the_latest_options(
    app: FastAPI, fake_native: FakeNative, tmp_path: Path
) -> None:
    fastapi_errata.setup(app, mode="runtime")
    first = app.openapi()
    snapshot = json.dumps(first)
    fastapi_errata.setup(app, mode="runtime", ignore=["4xx"])
    assert app.openapi() is first
    assert json.dumps(first) == snapshot
    assert len(fake_native.scans) == 1
    # The second setup replaced the first wrapper instead of stacking on it.
    app.openapi_schema = None
    fresh = app.openapi()
    assert len(fake_native.scans) == 2
    assert not is_documented(fresh)
    assert "OAuthFailed" in json.dumps(fresh["paths"])


def test_reset_documents_the_new_schema(app: FastAPI, fake_native: FakeNative) -> None:
    fastapi_errata.setup(app)
    first = app.openapi()
    app.openapi_schema = None
    second = app.openapi()
    assert second is not first
    assert is_documented(second)
    assert json.dumps(first) == json.dumps(second)
    assert len(fake_native.scans) == 2  # the map is not retained between schemas


def test_closure_does_not_retain_the_map(app: FastAPI, no_native: None) -> None:
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    app.openapi()
    gc.collect()
    assert not [obj for obj in gc.get_objects() if isinstance(obj, ErrorMap)]


def test_custom_openapi_function_is_wrapped(app_factory: Callable[[], FastAPI], no_native: None) -> None:
    app = app_factory()

    def custom_openapi() -> dict[str, Any]:
        if app.openapi_schema is None:
            app.openapi_schema = get_openapi(title="Custom", version="2", routes=app.routes)
        return app.openapi_schema

    app.openapi = custom_openapi  # type: ignore[method-assign]
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    schema = app.openapi()
    assert schema["info"]["title"] == "Custom"
    assert is_documented(schema)


def test_document_after_setup_marks_nothing_twice(app: FastAPI, no_native: None) -> None:
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    schema = app.openapi()
    snapshot = copy.deepcopy(schema)
    report = fastapi_errata.document(app, fastapi_errata.load(SAMPLE_MAP))
    assert schema == snapshot
    assert report.operations == 0


def test_concurrent_first_requests_document_once(app: FastAPI, fake_native: FakeNative) -> None:
    fastapi_errata.setup(app, mode="runtime")
    results: list[dict[str, Any]] = []
    barrier = threading.Barrier(8)

    def request() -> None:
        barrier.wait()
        results.append(app.openapi())

    threads = [threading.Thread(target=request) for _ in range(8)]
    for thread in threads:
        thread.start()
    for thread in threads:
        thread.join()
    assert all(is_documented(schema) for schema in results)
    assert len({json.dumps(schema) for schema in results}) == 1


def test_served_openapi_json_is_documented(app: FastAPI, no_native: None) -> None:
    fastapi_errata.setup(app, prebuilt=SAMPLE_MAP)
    response = TestClient(app).get("/openapi.json")
    assert response.status_code == 200
    assert is_documented(response.json())


def test_callers_arriving_during_documentation_get_the_finished_schema(
    app: FastAPI, fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch
) -> None:
    """A slow scan holds the first caller inside documentation; later callers must wait, not see a half-patch."""
    scanning = threading.Event()
    release = threading.Event()
    report = fake_native.report

    def slow_scan(*args: Any) -> str:
        scanning.set()
        assert release.wait(10)
        return report

    fake_native.scan = slow_scan  # type: ignore[method-assign]
    fastapi_errata.setup(app, mode="runtime")
    seen: list[bool] = []

    def request() -> None:
        schema = app.openapi()
        seen.append(is_documented(schema))  # checked the moment the call returns

    first = threading.Thread(target=request)
    first.start()
    assert scanning.wait(10)
    late = [threading.Thread(target=request) for _ in range(4)]
    for thread in late:
        thread.start()
    time.sleep(0.05)
    assert seen == []  # nobody returned while the schema was in flight
    release.set()
    for thread in [first, *late]:
        thread.join(10)
    assert seen == [True] * 5


class PanicException(BaseException):
    """Stands in for PyO3's `pyo3_runtime.PanicException`, which derives from `BaseException`."""


def test_base_exception_from_the_scanner_is_a_warning(
    app_factory: Callable[[], FastAPI], fake_native: FakeNative, errata_warnings: Warnings
) -> None:
    def panic(*args: Any) -> str:
        raise PanicException("called `Option::unwrap()` on a `None` value")

    fake_native.scan = panic  # type: ignore[method-assign]
    app = app_factory()
    fastapi_errata.setup(app, mode="runtime", isolate=False)
    assert app.openapi() == pristine(app_factory)
    (warning,) = errata_warnings()
    assert "PanicException: called `Option::unwrap()`" in warning


@pytest.mark.parametrize("stop", [KeyboardInterrupt, SystemExit, GeneratorExit])
def test_interrupts_propagate_and_the_schema_is_retried(
    app: FastAPI, fake_native: FakeNative, stop: type[BaseException]
) -> None:
    report = fake_native.report
    calls = 0

    def interrupted_once(*args: Any) -> str:
        nonlocal calls
        calls += 1
        if calls == 1:
            raise stop
        return report

    fake_native.scan = interrupted_once  # type: ignore[method-assign]
    fastapi_errata.setup(app, mode="runtime")
    with pytest.raises(stop):
        app.openapi()
    assert is_documented(app.openapi())
    assert calls == 2


def test_setup_swallows_base_exceptions(errata_warnings: Warnings) -> None:
    class Hostile:
        @property
        def openapi(self) -> Any:
            raise PanicException("boom")

    fastapi_errata.setup(Hostile())
    (warning,) = errata_warnings()
    assert "setup failed" in warning


# Oversized and hostile map files


def test_oversized_map_falls_back_in_auto_mode(
    app: FastAPI, tmp_path: Path, fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch, errata_warnings: Warnings
) -> None:
    shutil.copy(SAMPLE_MAP, tmp_path / "errata.json")
    monkeypatch.setattr(fastapi_errata._model, "MAX_MAP_BYTES", 100)
    monkeypatch.setattr(_setup, "load", lambda path: fastapi_errata.load(path, max_bytes=100))
    fastapi_errata.setup(app)
    assert is_documented(app.openapi())
    assert len(fake_native.scans) == 1
    (warning,) = errata_warnings()
    assert "100-byte limit" in warning


def test_deeply_nested_map_falls_back_in_auto_mode(
    app: FastAPI, tmp_path: Path, fake_native: FakeNative, errata_warnings: Warnings
) -> None:
    (tmp_path / "errata.json").write_text("[" * 200_000 + "]" * 200_000)
    fastapi_errata.setup(app)
    assert is_documented(app.openapi())
    (warning,) = errata_warnings()
    assert "nested too deeply" in warning


# Where the map is looked up


@pytest.mark.parametrize(
    ("files", "found"),
    [
        ({"errata.toml": 'output = "build/map.json"\n'}, "build/map.json"),
        ({"pyproject.toml": '[tool.errata]\noutput = "build/map.json"\n'}, "build/map.json"),
        ({"pyproject.toml": '[project]\nname = "x"\n'}, "errata.json"),
        # errata.toml wins whenever it exists, as in the scanner: the two files are not merged.
        ({"errata.toml": "", "pyproject.toml": '[tool.errata]\noutput = "other.json"\n'}, "errata.json"),
        ({"errata.toml": "output = [broken"}, "errata.json"),
        ({"errata.toml": "output = 3\n"}, "errata.json"),
    ],
)
def test_configured_output(app: FastAPI, tmp_path: Path, no_native: None, files: dict[str, str], found: str) -> None:
    root = tmp_path / "project"
    (root / "build").mkdir(parents=True)
    for name, text in files.items():
        (root / name).write_text(text)
    shutil.copy(SAMPLE_MAP, root / found)
    fastapi_errata.setup(app, root=root)
    assert is_documented(app.openapi())


def test_lookup_order(app_factory: Callable[[], FastAPI], tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    (tmp_path / "errata.toml").write_text('output = "configured.json"\n')
    paths = {
        name: write_map(tmp_path / f"{name}.json", lambda d, n=name: d["errors"][9].update(detail=n))
        for name in ("prebuilt", "env", "configured", "errata")
    }
    assert paths["errata"] == tmp_path / "errata.json"

    def detail_used(**options: Any) -> str:
        app = app_factory()
        fastapi_errata.setup(app, root=tmp_path, **options)
        components = app.openapi()["components"]["schemas"]
        return str(components["ListingNotFound"]["properties"]["detail"]["const"])

    monkeypatch.setenv("ERRATA_MAP", str(paths["env"]))
    assert detail_used(prebuilt=paths["prebuilt"]) == "prebuilt"
    assert detail_used() == "env"
    monkeypatch.delenv("ERRATA_MAP")
    assert detail_used() == "configured"
    (tmp_path / "errata.toml").unlink()
    assert detail_used() == "errata"


def test_explicit_config_file_names_the_output(app: FastAPI, tmp_path: Path, no_native: None) -> None:
    (tmp_path / "settings.toml").write_text('output = "elsewhere.json"\n')
    shutil.copy(SAMPLE_MAP, tmp_path / "elsewhere.json")
    fastapi_errata.setup(app, config_file=tmp_path / "settings.toml")
    assert is_documented(app.openapi())


# Suspicious results are reported


def test_empty_prebuilt_map_warns_with_its_path(app: FastAPI, tmp_path: Path, errata_warnings: Warnings) -> None:
    path = tmp_path / "empty.json"
    path.write_text('{"version": 1, "errors": [], "functions": {}}')
    fastapi_errata.setup(app, prebuilt=path)
    app.openapi()
    (warning,) = errata_warnings()
    assert str(path) in warning
    assert "lists no function" in warning


def test_empty_scan_warns_with_the_root(
    app: FastAPI, tmp_path: Path, fake_native: FakeNative, errata_warnings: Warnings
) -> None:
    fake_native.report = json.dumps(
        {"map": {"version": 1, "errors": [], "functions": {}}, "diagnostics": [], "stats": {"files": 0}}
    )
    fastapi_errata.setup(app, mode="runtime", root=tmp_path / "wrong")
    app.openapi()
    (warning,) = errata_warnings()
    assert str(tmp_path / "wrong") in warning
    assert "found no function that raises an HTTP error in 0 files" in warning


def test_failure_diagnostics_are_summarised_once(
    app: FastAPI, fake_native: FakeNative, errata_warnings: Warnings, caplog: pytest.LogCaptureFixture
) -> None:
    diagnostics = [
        {"kind": "syntax", "path": "a.py", "line": 1, "message": "bad syntax"},
        {"kind": "io", "path": "b.py", "line": None, "message": "permission denied"},
        {"kind": "io", "path": "c.py", "line": None, "message": "permission denied"},
        {"kind": "timeout", "path": None, "line": None, "message": "budget exceeded"},
        {"kind": "pattern", "path": None, "line": None, "message": "bad pattern"},
    ]
    fake_native.report = json.dumps(
        {"map": {"version": 1, "errors": [], "functions": {}}, "diagnostics": diagnostics, "stats": {}}
    )
    fastapi_errata.setup(app, mode="runtime")
    app.openapi()
    (warning,) = errata_warnings()  # no second warning about the (explained) empty map
    assert "io: 2, timeout: 1; first: b.py: permission denied" in warning
    debug = [record.getMessage() for record in caplog.records if record.levelno == logging.DEBUG]
    assert any("bad syntax" in message for message in debug)
    assert any("bad pattern" in message for message in debug)


def test_working_directory_at_filesystem_root_is_not_scanned(
    app: FastAPI, fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch, errata_warnings: Warnings
) -> None:
    monkeypatch.chdir(Path(Path.cwd().anchor))
    monkeypatch.setenv("ERRATA_MAP", "/nonexistent/errata.json")
    fastapi_errata.setup(app)
    assert not is_documented(app.openapi())
    assert fake_native.scans == []
    (warning,) = errata_warnings()
    assert "not scanning the filesystem root" in warning


def test_explicit_root_at_filesystem_root_is_respected(
    app: FastAPI, fake_native: FakeNative, monkeypatch: pytest.MonkeyPatch
) -> None:
    monkeypatch.setenv("ERRATA_MAP", "/nonexistent/errata.json")
    fastapi_errata.setup(app, root="/")
    assert is_documented(app.openapi())
    assert fake_native.scans[0][0] == "/"
