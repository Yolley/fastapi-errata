"""Pattern grammar (spec §4.8), driven by the case table shared with the Rust implementation."""

import json
from collections.abc import Callable
from typing import Any

import pytest

from fastapi_errata import ErrorInfo
from fastapi_errata._patterns import compile_patterns, parse
from tests_support import FIXTURES

TABLE: dict[str, Any] = json.loads((FIXTURES / "pattern_cases.json").read_text(encoding="utf-8"))
ERRORS: dict[str, ErrorInfo] = {
    entry["id"]: ErrorInfo(
        entry["status"], module=entry["module"], name=entry["name"], code=entry["code"], bases=entry["bases"]
    )
    for entry in TABLE["errors"]
}
CASES: list[dict[str, Any]] = TABLE["cases"]


def matching_ids(pattern: str) -> list[str] | None:
    matcher = parse(pattern)
    if matcher is None:
        return None
    return [identifier for identifier, error in ERRORS.items() if matcher(error)]


@pytest.mark.parametrize("case", CASES, ids=[ascii(case["pattern"]) for case in CASES])
def test_shared_case_table(case: dict[str, Any]) -> None:
    found = matching_ids(case["pattern"])
    if case["valid"]:
        assert found == case["matches"]
    else:
        assert found is None
        assert case["matches"] == []


def test_table_covers_every_row_of_the_spec() -> None:
    """Every kind of pattern, valid and invalid, with and without the subclass flag, is in the table."""
    valid = [case["pattern"] for case in CASES if case["valid"]]
    invalid = [case["pattern"] for case in CASES if not case["valid"]]
    assert {"404", "4xx", "NotFound", "NotFound+", "app.errors:ListingNotFound", "app.lib.errors:NotFound+"} <= set(
        valid
    )
    assert {"600", "40", "6xx", "", "404+", "a..b"} <= set(invalid)
    # Inline errors are matched by status patterns only.
    inline = {"inline_404", "inline_500"}
    for case in CASES:
        if case["valid"] and inline & set(case["matches"]):
            assert case["pattern"].strip()[:1].isdigit(), case


@pytest.mark.parametrize("value", [None, 404, b"404", ["404"]])
def test_non_string_patterns_are_invalid(value: Any) -> None:
    assert parse(value) is None


def test_invalid_pattern_logged_once_and_matches_nothing(errata_warnings: Callable[[], list[str]]) -> None:
    matcher = compile_patterns(["40", "LISTING_NOT_FOUND"])
    assert matcher is not None
    assert [name for name, error in ERRORS.items() if matcher(error)] == ["listing_not_found"]
    assert len(errata_warnings()) == 1
    assert "'40'" in errata_warnings()[0]


def test_only_invalid_patterns_compile_to_none(errata_warnings: Callable[[], list[str]]) -> None:
    assert compile_patterns(["bad pattern"]) is None
    assert compile_patterns([]) is None
    assert len(errata_warnings()) == 1


def test_single_string_is_one_pattern() -> None:
    matcher = compile_patterns("5xx")
    assert matcher is not None
    assert [name for name, error in ERRORS.items() if matcher(error)] == ["bad_gateway", "inline_500"]
