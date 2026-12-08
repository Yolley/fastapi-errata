import json
import os
from pathlib import Path

import pytest

import fastapi_errata
from fastapi_errata import ErrorInfo, ErrorMap, ScanResult
from tests_support import SAMPLE_MAP


def test_load_sample_map() -> None:
    error_map = fastapi_errata.load(SAMPLE_MAP)
    assert error_map.version == 1
    assert error_map.generator == "errata 0.1.0"
    assert len(error_map.errors) == 18
    assert len(error_map) == 20
    found = error_map.lookup("sample_app.dependencies:AuthDependency.__call__")
    assert [error.name for error in found] == ["InvalidToken", "NotAuthenticated"]
    listing_not_found = error_map.errors[9]
    assert listing_not_found.qualified_name == "sample_app.errors:ListingNotFound"
    assert listing_not_found.bases == ("sample_app.errors:NotFound", "sample_app.errors:DetailedHTTPException")
    assert not listing_not_found.is_inline
    assert error_map.errors[0].is_inline
    assert error_map.errors[0].qualified_name is None


def test_lookup_of_unknown_key_is_empty() -> None:
    assert fastapi_errata.load(SAMPLE_MAP).lookup("nowhere:nothing") == []


def test_load_keeps_functions_as_plain_json() -> None:
    error_map = fastapi_errata.load(SAMPLE_MAP)
    assert type(error_map.functions) is dict
    assert not hasattr(error_map, "__dict__")
    assert not hasattr(error_map.errors[0], "__dict__")


@pytest.mark.parametrize("version", [0, 2, "1", None])
def test_unsupported_version_is_rejected(tmp_path: Path, version: object) -> None:
    path = tmp_path / "errata.json"
    path.write_text(json.dumps({"version": version, "errors": [], "functions": {}}))
    with pytest.raises(ValueError, match="format version"):
        fastapi_errata.load(path)


@pytest.mark.parametrize(
    "payload",
    [
        "[]",
        '{"version": 1, "errors": {}, "functions": {}}',
        '{"version": 1, "errors": [], "functions": []}',
        '{"version": 1, "errors": [{"status": "404"}], "functions": {}}',
        '{"version": 1, "errors": [{"status": 99}], "functions": {}}',
        '{"version": 1, "errors": [{"status": 404, "module": "a"}], "functions": {}}',
        '{"version": 1, "errors": [{"status": 404, "detail": 3}], "functions": {}}',
        '{"version": 1, "errors": [{"status": 404, "bases": "a:B"}], "functions": {}}',
        '{"version": 1, "errors": [7], "functions": {}}',
        "{not json",
        "\xff\xfe",
    ],
)
def test_corrupt_map_is_rejected(tmp_path: Path, payload: str) -> None:
    path = tmp_path / "errata.json"
    path.write_bytes(payload.encode("latin-1"))
    with pytest.raises(ValueError, match="error map"):
        fastapi_errata.load(path)


def test_missing_and_unreadable_files_raise_oserror(tmp_path: Path) -> None:
    with pytest.raises(FileNotFoundError):
        fastapi_errata.load(tmp_path / "absent.json")
    with pytest.raises((IsADirectoryError, PermissionError)):
        fastapi_errata.load(tmp_path)  # a directory


@pytest.mark.parametrize("bad", [-1, 18, "0", 1.0, None])
def test_out_of_range_index_fails_on_lookup(bad: object) -> None:
    data = json.loads(SAMPLE_MAP.read_text())
    data["functions"]["broken:fn"] = [0, bad]
    error_map = ErrorMap.from_json(data)
    with pytest.raises(ValueError, match="broken:fn"):
        error_map.lookup("broken:fn")


def test_error_info_equality_and_repr() -> None:
    first = ErrorInfo(404, module="m", name="C", detail="x", code="C", bases=["m:B"])
    second = ErrorInfo(404, module="m", name="C", detail="x", code="C", bases=("m:B",))
    assert first == second
    assert hash(first) == hash(second)
    assert first != ErrorInfo(404, detail="x")
    assert "m:C" in repr(first)
    assert "inline" in repr(ErrorInfo(400, detail="y"))


def test_scan_result_from_report() -> None:
    report = json.dumps(
        {
            "map": json.loads(SAMPLE_MAP.read_text()),
            "diagnostics": [{"kind": "syntax", "path": "a.py", "line": 3, "message": "bad"}, "junk"],
            "stats": {"files": 3},
        }
    )
    result = ScanResult.from_json(report)
    assert len(result.map.errors) == 18
    assert result.diagnostics == ({"kind": "syntax", "path": "a.py", "line": 3, "message": "bad"},)
    assert result.stats == {"files": 3}
    assert "diagnostics=1" in repr(result)


@pytest.mark.parametrize(
    "text",
    ["", "null", "[]", '{"map": null}', '{"map": {"version": 1, "errors": [], "functions": {}}, "diagnostics": 3}'],
)
def test_scan_result_rejects_garbage(text: str) -> None:
    with pytest.raises(ValueError):  # noqa: PT011 - any of several messages
        ScanResult.from_json(text)


def test_detail_hint_is_optional() -> None:
    data = json.loads(SAMPLE_MAP.read_text())
    data["errors"][9]["detail"] = None
    data["errors"][9]["detail_hint"] = "Listing not found"
    error_map = ErrorMap.from_json(data)
    assert error_map.errors[9].detail is None
    assert error_map.errors[9].detail_hint == "Listing not found"
    assert error_map.errors[0].detail_hint is None  # key absent
    assert error_map.errors[9] != fastapi_errata.load(SAMPLE_MAP).errors[9]


def test_non_string_detail_hint_is_rejected() -> None:
    with pytest.raises(ValueError, match="non-string detail_hint"):
        ErrorMap.from_json({"version": 1, "errors": [{"status": 404, "detail_hint": 3}], "functions": {}})


def test_load_refuses_files_over_the_size_cap(tmp_path: Path) -> None:
    path = tmp_path / "errata.json"
    path.write_bytes(SAMPLE_MAP.read_bytes())
    size = path.stat().st_size
    assert len(fastapi_errata.load(path, max_bytes=size)) == 20
    with pytest.raises(ValueError, match=f"{size} bytes, more than the {size - 1}-byte limit"):
        fastapi_errata.load(path, max_bytes=size - 1)


def test_load_bounds_the_read_when_the_size_is_unknown(tmp_path: Path, monkeypatch: pytest.MonkeyPatch) -> None:
    """A pipe or a growing file reports a size of 0; the read itself must still stop at the cap."""
    path = tmp_path / "errata.json"
    path.write_bytes(SAMPLE_MAP.read_bytes())
    monkeypatch.setattr(fastapi_errata._model.os, "fstat", lambda fd: os.stat_result((0,) * 6 + (0,) + (0,) * 3))
    with pytest.raises(ValueError, match="more than the 100-byte limit"):
        fastapi_errata.load(path, max_bytes=100)


def test_default_size_cap() -> None:
    assert fastapi_errata._model.MAX_MAP_BYTES == 64 * 1024 * 1024


@pytest.mark.parametrize("depth", [10_000, 1_000_000])
def test_deeply_nested_json_is_a_corrupt_map(tmp_path: Path, depth: int) -> None:
    path = tmp_path / "errata.json"
    path.write_text("[" * depth + "]" * depth)
    with pytest.raises(ValueError, match=r"nested too deeply|expected a JSON object"):
        fastapi_errata.load(path)
    with pytest.raises(ValueError, match=r"nested too deeply|expected a JSON object"):
        ScanResult.from_json('{"map": ' + "[" * depth + "]" * depth + "}")


def test_failed_scan_result() -> None:
    result = ScanResult.failed("timeout", "too slow")
    assert len(result.map) == 0
    assert result.map.version == 1
    assert result.diagnostics == ({"kind": "timeout", "path": None, "line": None, "message": "too slow"},)
