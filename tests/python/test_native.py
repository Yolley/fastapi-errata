"""End to end against the real extension: skipped until `fastapi_errata._native` is built (`make develop`).

The expectations come from the sample app's source, not from scanner output: they check that the scanner's keys
are the `__qualname__`s Python reports at runtime, and that errors propagate the way the spec says.

Tests of features added by a later revision of the contract (`detail_hint`, the §4.8 grammar) probe the installed
build first and are skipped, with the reason, when it predates them.
"""

import json
from pathlib import Path
from typing import Any

import pytest
from fastapi import FastAPI

import fastapi_errata
from fastapi_errata import ErrorInfo
from fastapi_errata.__main__ import main
from tests_support import FIXTURES, SAMPLE_MAP, SAMPLE_ROOT

native = pytest.importorskip("fastapi_errata._native", reason="the native extension is not built")

OPTIONS: dict[str, Any] = {"include": ["sample_app"], "code_style": "screaming-snake"}


def described(error: ErrorInfo) -> tuple[int, str | None, str | None, str | None, str | None]:
    return (error.status, error.module, error.name, error.detail, error.code)


def ordered(errors: Any) -> list[tuple[int, str | None, str | None, str | None, str | None]]:
    """Sorted descriptions; inline errors carry `None` fields, which do not compare with strings."""
    return sorted(map(described, errors), key=lambda fields: (fields[0], *(field or "" for field in fields[1:])))


@pytest.fixture(scope="module")
def scanned() -> fastapi_errata.ScanResult:
    return fastapi_errata.scan(SAMPLE_ROOT, **OPTIONS)


def test_extension_metadata() -> None:
    assert native.FORMAT_VERSION == 1
    assert isinstance(native.__version__, str)
    assert fastapi_errata.__version__ == native.__version__


def test_scan_reports_no_hard_failure(scanned: fastapi_errata.ScanResult) -> None:
    kinds = {diagnostic.get("kind") for diagnostic in scanned.diagnostics}
    assert not kinds & {"panic", "timeout", "config", "io"}, scanned.diagnostics
    assert scanned.map.version == 1


def test_scanner_keys_match_runtime_qualnames(scanned: fastapi_errata.ScanResult) -> None:
    expected = fastapi_errata.load(SAMPLE_MAP)  # written by hand from the sample app's source
    for key in expected.functions:
        assert ordered(scanned.map.lookup(key)) == ordered(expected.lookup(key)), key


def test_error_class_fields(scanned: fastapi_errata.ScanResult) -> None:
    by_name = {error.qualified_name: error for error in scanned.map.errors if error.name}
    listing = by_name["sample_app.errors:ListingNotFound"]
    assert described(listing) == (404, "sample_app.errors", "ListingNotFound", "Listing not found", "LISTING_NOT_FOUND")
    assert listing.bases == ("sample_app.errors:NotFound", "sample_app.errors:DetailedHTTPException")
    assert by_name["sample_app.errors:OAuthFailed"].code == "O_AUTH_FAILED"
    assert by_name["sample_app.errors:RateLimited"].status == 429
    assert by_name["sample_app.billing.errors:NotFound"].detail == "Invoice not found"


def test_inline_errors(scanned: fastapi_errata.ScanResult) -> None:
    inline = {(error.status, error.detail) for error in scanned.map.errors if error.is_inline}
    assert {
        (400, "Invalid listing id"),
        (400, "Invalid sort key"),
        (400, "Limit too large"),
        (400, "Missing state"),
        (404, "Report not found"),
        (422, None),
        (429, "Quota exceeded"),
        (502, "Upstream timeout"),
    } <= inline


def test_runtime_setup_end_to_end(app: FastAPI, errata_warnings: Any) -> None:
    fastapi_errata.setup(app, mode="runtime", root=SAMPLE_ROOT, **OPTIONS)
    schema = app.openapi()
    assert errata_warnings() == []
    paths = schema["paths"]

    def schema_of(path: str, method: str, status: str) -> Any:
        return paths[path][method]["responses"][status]["content"]["application/json"]["schema"]

    ref = "#/components/schemas/"
    # Nested Depends chain + class-based auth instance + router-level partial dependency.
    listing = paths["/listings/{listing_id}"]["get"]["responses"]
    assert sorted(listing) == ["200", "400", "401", "404", "422", "429"]
    assert schema_of("/listings/{listing_id}", "get", "404") == {"$ref": ref + "ListingNotFound"}
    assert schema_of("/listings/{listing_id}", "get", "401") == {
        "anyOf": [{"$ref": ref + "InvalidToken"}, {"$ref": ref + "NotAuthenticated"}]
    }
    # Include-level dependency with an inherited __call__, on a nested router.
    assert schema_of("/admin/v1/reports/{report_id}", "get", "401") == {
        "anyOf": [{"$ref": ref + "InvalidToken"}, {"$ref": ref + "NotAuthenticated"}]
    }
    assert paths["/admin/v1/reports/{report_id}"]["get"]["responses"]["404"]["description"] == "Report not found"
    # Class dependency, classmethod and bound-method dependencies.
    assert schema_of("/listings", "get", "400")["properties"]["detail"]["enum"] == [
        "Invalid sort key",
        "Limit too large",
    ]
    # Decorated endpoint and hand-written responses, merged.
    lock = paths["/listings/{listing_id}/lock"]["post"]["responses"]
    assert lock["409"]["description"] == "Someone else is editing this listing"
    assert schema_of("/listings/{listing_id}/lock", "post", "409") == {"$ref": ref + "ListingLocked"}
    assert schema_of("/listings/{listing_id}/lock", "post", "403") == {"$ref": ref + "PermissionDenied"}
    # Errors through a helper function.
    assert schema_of("/oauth/callback", "get", "502")["anyOf"][0] == {"$ref": ref + "OAuthFailed"}
    # Hidden routes stay out.
    assert "Never documented" not in json.dumps(schema)


def test_cli_without_arguments_exits_zero() -> None:
    assert main(["--help"]) == 0


# Isolation, against the real extension


def test_isolated_scan_matches_in_process(scanned: fastapi_errata.ScanResult) -> None:
    isolated = fastapi_errata.scan(SAMPLE_ROOT, isolate=True, **OPTIONS)
    assert not [d for d in isolated.diagnostics if d.get("kind") in {"panic", "timeout"}], isolated.diagnostics
    assert ordered(isolated.map.errors) == ordered(scanned.map.errors)
    assert dict(isolated.map.functions) == dict(scanned.map.functions)


def test_runtime_setup_in_process_matches_isolated(app_factory: Any) -> None:
    isolated, in_process = app_factory(), app_factory()
    fastapi_errata.setup(isolated, mode="runtime", root=SAMPLE_ROOT, **OPTIONS)
    fastapi_errata.setup(in_process, mode="runtime", root=SAMPLE_ROOT, isolate=False, **OPTIONS)
    assert json.dumps(isolated.openapi()) == json.dumps(in_process.openapi())


def test_cli_runs_in_a_child_and_streams_its_output(capfd: pytest.CaptureFixture[str]) -> None:
    assert main(["--version"]) == 0
    captured = capfd.readouterr()
    assert native.__version__ in captured.out + captured.err


# Features of the revised contract: probed, because an older build of the extension may still be installed


def _write_project(root: Path, files: dict[str, str]) -> Path:
    for name, text in files.items():
        path = root / name
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_text(text, encoding="utf-8")
    return root


HINT_PROJECT = {
    "app/__init__.py": "",
    "app/errors.py": (
        "from fastapi import HTTPException\n"
        "class InvalidInput(HTTPException):\n"
        "    STATUS_CODE = 422\n"
        "    DETAIL = 'Invalid input'\n"
        "    def __init__(self, reason: str) -> None:\n"
        "        super().__init__(status_code=self.STATUS_CODE, detail=f'{self.DETAIL}: {reason}')\n"
        "def submit() -> None:\n"
        "    raise InvalidInput('too long')\n"
    ),
}


def test_detail_hint(tmp_path: Path) -> None:
    """Needs a build with spec §3 `detail_hint` and the §4.4 initializer chain."""
    result = fastapi_errata.scan(_write_project(tmp_path, HINT_PROJECT), include=["app"])
    (error,) = result.map.lookup("app.errors:submit")
    if error.detail is not None:
        pytest.skip(
            "needs the fastapi_errata._native build with the spec §4.4 initializer chain (f-string detail → null)"
        )
    if error.detail_hint is None:
        pytest.skip("needs the fastapi_errata._native build that writes `detail_hint` (spec §3)")
    assert (error.status, error.detail, error.detail_hint) == (422, None, "Invalid input")


#: The error table of `pattern_cases.json`, as source: one function per error id, raising that error.
PATTERN_PROJECT = {
    "app/__init__.py": "",
    "app/lib/__init__.py": "",
    "app/lib/errors.py": (
        "from fastapi import HTTPException\n"
        "class DetailedHTTPException(HTTPException):\n"
        "    STATUS_CODE = 500\n"
        "    DETAIL = 'Server error'\n"
        "    def __init__(self) -> None:\n"
        "        super().__init__(status_code=self.STATUS_CODE, detail=self.DETAIL)\n"
        "class NotFound(DetailedHTTPException):\n"
        "    STATUS_CODE = 404\n"
        "    CODE = 'NOT_FOUND'\n"
    ),
    "app/errors.py": (
        "from app.lib.errors import DetailedHTTPException, NotFound\n"
        "class ListingNotFound(NotFound):\n"
        "    CODE = 'LISTING_NOT_FOUND'\n"
        "class Locks:\n"
        "    class Held(DetailedHTTPException):\n"
        "        STATUS_CODE = 409\n"
        "        CODE = 'HELD'\n"
        "class Clash(DetailedHTTPException):\n"
        "    STATUS_CODE = 409\n"
        "    CODE = 'NotFound'\n"
        "class BadGateway(DetailedHTTPException):\n"
        "    STATUS_CODE = 502\n"
    ),
    "app/fehler.py": (
        "from fastapi import HTTPException\n"
        "class Ärger(HTTPException):\n"
        "    STATUS_CODE = 400\n"
        "    DETAIL = 'Ärger'\n"
        "    CODE = 'ÄRGER'\n"
    ),
    "app/routes.py": (
        "from fastapi import HTTPException\n"
        "from app.errors import BadGateway, Clash, ListingNotFound, Locks\n"
        "from app.fehler import Ärger\n"
        "from app.lib.errors import NotFound\n"
        "def not_found():\n    raise NotFound()\n"
        "def listing_not_found():\n    raise ListingNotFound()\n"
        "def held():\n    raise Locks.Held()\n"
        "def clash():\n    raise Clash()\n"
        "def bad_gateway():\n    raise BadGateway()\n"
        "def aerger():\n    raise Ärger()\n"
        "def inline_404():\n    raise HTTPException(status_code=404, detail='Warehouse not found')\n"
        "def inline_500():\n    raise HTTPException(status_code=500, detail='Boom')\n"
    ),
}


@pytest.fixture(scope="module")
def pattern_project(tmp_path_factory: pytest.TempPathFactory) -> Path:
    root = _write_project(tmp_path_factory.mktemp("patterns"), PATTERN_PROJECT)
    probe = fastapi_errata.scan(root, include=["app"], ignore=["600"])
    if not any(diagnostic.get("kind") == "pattern" for diagnostic in probe.diagnostics):
        pytest.skip("needs the fastapi_errata._native build with the spec §4.8 grammar (`600` must be unparseable)")
    return root


def _pattern_cases() -> list[dict[str, Any]]:
    table = json.loads((FIXTURES / "pattern_cases.json").read_text(encoding="utf-8"))
    return list(table["cases"])


@pytest.mark.parametrize("case", _pattern_cases(), ids=lambda case: ascii(case["pattern"]))
def test_rust_pattern_grammar_agrees_with_the_shared_table(pattern_project: Path, case: dict[str, Any]) -> None:
    """The Rust `ignore` setting against `pattern_cases.json`: what a pattern matches is what it removes."""
    result = fastapi_errata.scan(pattern_project, include=["app"], code_style="none", ignore=[case["pattern"]])
    everything = [entry["id"] for entry in json.loads((FIXTURES / "pattern_cases.json").read_text())["errors"]]
    remaining = [name for name in everything if result.map.lookup(f"app.routes:{name}")]
    assert remaining == [name for name in everything if name not in case["matches"]]
    reported = any(diagnostic.get("kind") == "pattern" for diagnostic in result.diagnostics)
    assert reported is not case["valid"]
