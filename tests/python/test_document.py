"""The join and the patch, against the sample app and the hand-written map."""

import copy
import importlib.util
import json
from collections.abc import Callable
from pathlib import Path
from typing import Any, Literal

import jsonschema
import pytest
from fastapi import FastAPI
from pydantic import BaseModel, RootModel

import fastapi_errata
from fastapi_errata import ErrorInfo, ErrorMap
from fastapi_errata._patch import REF_PREFIX, _body_schema, _same_body, _string_schema, reason_phrase
from sample_app.billing.router import router as billing_router
from sample_app.main import create_app
from sample_app.routers import admin, listings
from sample_app.routers.admin import reports
from tests_support import SAMPLE_MAP


@pytest.fixture
def error_map() -> ErrorMap:
    return fastapi_errata.load(SAMPLE_MAP)


def documented(app: FastAPI, error_map: ErrorMap, **options: Any) -> dict[str, Any]:
    schema = app.openapi()
    fastapi_errata.document(app, error_map, schema=schema, **options)
    return schema


def responses(schema: dict[str, Any], path: str, method: str) -> dict[str, Any]:
    return schema["paths"][path][method]["responses"]  # type: ignore[no-any-return]


def body(response: dict[str, Any]) -> Any:
    return response["content"]["application/json"]["schema"]


def ref(name: str) -> dict[str, str]:
    return {"$ref": REF_PREFIX + name}


def inline(detail: str | None) -> dict[str, Any]:
    schema: dict[str, Any] = {"title": "Detail", "type": "string"}
    if detail is not None:
        schema = {"const": detail, **schema}
    return {"properties": {"detail": schema}, "required": ["detail"], "type": "object"}


def test_component_shape_matches_pydantic(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map)
    assert schema["components"]["schemas"]["ListingNotFound"] == {
        "properties": {
            "detail": {"const": "Listing not found", "title": "Detail", "type": "string"},
            "code": {"const": "LISTING_NOT_FOUND", "title": "Code", "type": "string"},
        },
        "required": ["detail", "code"],
        "title": "ListingNotFound",
        "type": "object",
    }


def test_error_without_code_and_dynamic_detail() -> None:
    assert _body_schema(_string_schema(None, use_const=True), None, "Boom", use_const=True) == {
        "properties": {"detail": {"title": "Detail", "type": "string"}},
        "required": ["detail"],
        "title": "Boom",
        "type": "object",
    }


def test_read_listing_responses(app: FastAPI, error_map: ErrorMap) -> None:
    found = responses(documented(app, error_map), "/listings/{listing_id}", "get")
    assert list(found) == ["200", "400", "401", "404", "422", "429"]
    assert found["400"] == {
        "description": "Invalid listing id",
        "content": {"application/json": {"schema": inline("Invalid listing id")}},
    }
    assert found["401"] == {
        "description": "- **INVALID_TOKEN**: Invalid token\n- **NOT_AUTHENTICATED**: Not authenticated",
        "content": {"application/json": {"schema": {"anyOf": [ref("InvalidToken"), ref("NotAuthenticated")]}}},
    }
    assert found["404"] == {
        "description": "Listing not found",
        "content": {"application/json": {"schema": ref("ListingNotFound")}},
    }
    # `RateLimited` is taken by a different hand-written model of the billing router.
    assert body(found["429"]) == ref("RateLimited2")


def test_only_operations_in_the_schema_are_documented(app: FastAPI, error_map: ErrorMap) -> None:
    before = app.openapi()
    paths_before = {path: set(item) for path, item in before["paths"].items()}
    schema = documented(app, error_map)
    assert {path: set(item) for path, item in schema["paths"].items()} == paths_before
    text = json.dumps(schema)
    assert "Never documented" not in text
    assert "INTERNAL_ONLY" not in text
    assert "InternalOnly" not in schema["components"]["schemas"]


def test_include_level_dependency_documents_401(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map)
    for path, method in [
        ("/admin/users/{user_id}", "get"),
        ("/admin/v1/reports/{report_id}", "get"),
        ("/admin/listings/{listing_id}", "delete"),
    ]:
        assert body(responses(schema, path, method)["401"]) == {"anyOf": [ref("InvalidToken"), ref("NotAuthenticated")]}
    assert "401" not in responses(schema, "/invoices/{invoice_id}", "get")


def test_router_level_dependency_documents_429_on_every_listing_route(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map)
    for path, method in [
        ("/listings", "get"),
        ("/listings/{listing_id}", "get"),
        ("/listings/{listing_id}/lock", "post"),
    ]:
        found = body(responses(schema, path, method)["429"])
        assert ref("RateLimited2") in found.get("anyOf", [found])


def test_inline_errors_fold_and_mix_with_classes(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map)
    listing = responses(schema, "/listings", "get")
    assert listing["400"] == {
        "description": "- Invalid sort key\n- Limit too large",
        "content": {
            "application/json": {
                "schema": {
                    "properties": {
                        "detail": {"enum": ["Invalid sort key", "Limit too large"], "title": "Detail", "type": "string"}
                    },
                    "required": ["detail"],
                    "type": "object",
                }
            }
        },
    }
    assert body(listing["429"]) == {"anyOf": [ref("RateLimited2"), inline("Quota exceeded")]}
    oauth = responses(schema, "/oauth/callback", "get")
    assert oauth["502"] == {
        "description": "- **O_AUTH_FAILED**: Identity provider failed\n- Upstream timeout",
        "content": {"application/json": {"schema": {"anyOf": [ref("OAuthFailed"), inline("Upstream timeout")]}}},
    }


def test_component_reuse_and_name_clashes(app: FastAPI, error_map: ErrorMap) -> None:
    pristine = app.openapi()
    hand_written_permission = copy.deepcopy(pristine["components"]["schemas"]["PermissionDenied"])
    hand_written_rate = copy.deepcopy(pristine["components"]["schemas"]["RateLimited"])
    schema = documented(app, error_map)
    components = schema["components"]["schemas"]
    # Equal shape (docstring aside): reused, not duplicated, and left exactly as Pydantic rendered it.
    assert components["PermissionDenied"] == hand_written_permission
    assert "PermissionDenied2" not in components
    # Different shape: the error class gets a numeric suffix, never a module path.
    assert components["RateLimited"] == hand_written_rate
    assert components["RateLimited2"]["title"] == "RateLimited"
    # Two error classes named NotFound: the first in map order (billing) keeps the short name.
    assert components["NotFound"]["properties"]["detail"]["const"] == "Invoice not found"
    assert components["NotFound2"]["properties"]["detail"]["const"] == "Not found"
    assert body(responses(schema, "/admin/users/{user_id}", "get")["404"]) == ref("NotFound2")
    assert body(responses(schema, "/invoices/{invoice_id}", "get")["404"]) == ref("NotFound")
    assert list(components) == sorted(components)


def test_merge_is_the_default(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map)
    lock = responses(schema, "/listings/{listing_id}/lock", "post")
    # Same component as the hand-written model: one $ref; FastAPI's generic "Forbidden" gives way to the detail.
    assert lock["403"] == {
        "description": "Permission denied",
        "content": {"application/json": {"schema": ref("PermissionDenied")}},
    }
    # Hand-written description is kept; the schema is added.
    assert lock["409"] == {
        "description": "Someone else is editing this listing",
        "content": {"application/json": {"schema": ref("ListingLocked")}},
    }
    # FastAPI's own 422 and a dynamic-detail 422 error become one anyOf.
    report = responses(schema, "/admin/v1/reports/{report_id}", "get")
    assert report["422"] == {
        "description": "Validation Error",
        "content": {"application/json": {"schema": {"anyOf": [ref("HTTPValidationError"), inline(None)]}}},
    }
    # The billing router's hand-written 429 has no errata error: untouched.
    invoice = responses(schema, "/invoices/{invoice_id}", "get")
    assert invoice["429"]["description"] == "Slow down"
    assert body(invoice["429"]) == ref("RateLimited")


def test_merge_with_existing_anyof_and_other_media(app: FastAPI, error_map: ErrorMap) -> None:
    schema = app.openapi()
    operation = schema["paths"]["/listings/{listing_id}"]["get"]
    operation["responses"]["404"] = {
        "description": "Custom",
        "content": {
            "application/json": {"schema": {"anyOf": [ref("ListingNotFound"), {"type": "null"}]}, "example": None},
            "text/plain": {"schema": {"type": "string"}},
        },
        "headers": {"X-Trace": {"schema": {"type": "string"}}},
    }
    fastapi_errata.document(app, error_map, schema=schema)
    merged = operation["responses"]["404"]
    assert merged["description"] == "Custom"
    assert merged["headers"] == {"X-Trace": {"schema": {"type": "string"}}}
    assert merged["content"]["text/plain"] == {"schema": {"type": "string"}}
    assert merged["content"]["application/json"] == {
        "schema": {"anyOf": [ref("ListingNotFound"), {"type": "null"}]},
        "example": None,
    }


def test_keep_leaves_existing_statuses_alone(app: FastAPI, error_map: ErrorMap) -> None:
    pristine = app.openapi()
    lock_before = copy.deepcopy(responses(pristine, "/listings/{listing_id}/lock", "post"))
    schema = documented(app, error_map, on_conflict="keep")
    lock = responses(schema, "/listings/{listing_id}/lock", "post")
    for status in ("200", "403", "409", "422"):
        assert lock[status] == lock_before[status]
    assert body(lock["404"]) == ref("ListingNotFound")


def test_replace_overwrites_existing_statuses(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map, on_conflict="replace")
    lock = responses(schema, "/listings/{listing_id}/lock", "post")
    assert lock["409"] == {
        "description": "Listing is locked",
        "content": {"application/json": {"schema": ref("ListingLocked")}},
    }
    report = responses(schema, "/admin/v1/reports/{report_id}", "get")
    assert report["422"] == {
        "description": reason_phrase(422),
        "content": {"application/json": {"schema": inline(None)}},
    }
    # The success response is never an error status, so it is untouched.
    assert lock["200"]["description"] == "Successful Response"


def test_invalid_on_conflict(app: FastAPI, error_map: ErrorMap) -> None:
    with pytest.raises(ValueError, match="on_conflict"):
        fastapi_errata.document(app, error_map, on_conflict="overwrite")  # type: ignore[arg-type]


@pytest.mark.parametrize(
    ("patterns", "gone", "kept"),
    [
        (["404"], ["ListingNotFound"], ["InvalidToken", "RateLimited"]),
        (["4xx"], ["ListingNotFound", "InvalidToken", "Invalid listing id"], ["OAuthFailed"]),
        (["5xx"], ["OAuthFailed", "Upstream timeout"], ["ListingNotFound"]),
        (["ListingNotFound"], ["ListingNotFound"], ["Invoice not found", "NotFound2"]),
        (["sample_app.errors.NotFound"], ["NotFound2"], ["ListingNotFound", "Invoice not found"]),
        (["sample_app.errors:NotFound+"], ["ListingNotFound", "NotFound2"], ["Invoice not found"]),
        (["NotFound+"], ["ListingNotFound", "Invoice not found", "Not found"], ["Report not found"]),
        (["NOT_AUTHENTICATED"], ["NotAuthenticated"], ["InvalidToken"]),
        (["NotAuthenticated+"], ["NotAuthenticated", "InvalidToken"], ["ListingNotFound"]),
        (["DetailedHTTPException+"], ["ListingNotFound", "OAuthFailed"], ["Invalid listing id", "Upstream timeout"]),
        (["not a pattern", "429"], ["RateLimited2", "Quota exceeded"], ["ListingNotFound"]),
    ],
)
def test_ignore_patterns(
    app_factory: Callable[[], FastAPI],
    error_map: ErrorMap,
    patterns: list[str],
    gone: list[str],
    kept: list[str],
) -> None:
    app = app_factory()
    schema = app.openapi()
    pristine_components = set(schema["components"]["schemas"])
    fastapi_errata.document(app, error_map, schema=schema, ignore=patterns)
    documented_text = json.dumps(
        {
            "paths": schema["paths"],
            "components": {
                name: value
                for name, value in schema["components"]["schemas"].items()
                if name not in pristine_components
            },
        }
    )
    for needle in gone:
        assert needle not in documented_text, needle
    for needle in kept:
        assert needle in documented_text, needle


def test_output_is_deterministic(app_factory: Callable[[], FastAPI], error_map: ErrorMap) -> None:
    first = documented(app_factory(), error_map)
    second = documented(app_factory(), fastapi_errata.load(SAMPLE_MAP))
    assert json.dumps(first) == json.dumps(second)


def test_component_names_do_not_depend_on_route_order(error_map: ErrorMap) -> None:
    forward, backward = FastAPI(), FastAPI()
    forward.include_router(billing_router)
    forward.include_router(admin.router, prefix="/admin")
    forward.include_router(listings.router)
    backward.include_router(listings.router)
    backward.include_router(admin.router, prefix="/admin")
    backward.include_router(billing_router)
    first, second = documented(forward, error_map), documented(backward, error_map)
    assert first["components"] == second["components"]


def test_document_is_idempotent(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map)
    snapshot = json.dumps(schema)
    report = fastapi_errata.document(app, error_map, schema=schema)
    assert json.dumps(schema) == snapshot
    assert (report.operations, report.responses, report.components) == (0, 0, ())


def test_report(app: FastAPI, error_map: ErrorMap) -> None:
    report = fastapi_errata.document(app, error_map, schema=app.openapi())
    assert report.operations == 8
    assert report.errors == 17  # every error but InternalOnly
    assert "ListingNotFound" in report.components
    assert "PermissionDenied" not in report.components  # reused
    assert report.responses > report.operations
    assert "operations=8" in repr(report)


def test_document_without_schema_uses_the_app_schema(app: FastAPI, error_map: ErrorMap) -> None:
    fastapi_errata.document(app, error_map)
    assert "404" in responses(app.openapi(), "/listings/{listing_id}", "get")


def test_failure_inside_the_join_leaves_schema_untouched(app: FastAPI, error_map: ErrorMap) -> None:
    schema = app.openapi()
    snapshot = copy.deepcopy(schema)
    functions = dict(error_map.functions)
    functions["sample_app.main:oauth_callback"] = [3, 999]  # processed after other routes were planned
    broken = ErrorMap(error_map.errors, functions)
    with pytest.raises(ValueError, match="999"):
        fastapi_errata.document(app, broken, schema=schema)
    assert schema == snapshot


def test_openapi_30_uses_enum_instead_of_const(app: FastAPI, error_map: ErrorMap) -> None:
    schema = app.openapi()
    schema["openapi"] = "3.0.3"
    fastapi_errata.document(app, error_map, schema=schema)
    detail = schema["components"]["schemas"]["ListingNotFound"]["properties"]["detail"]
    assert detail == {"enum": ["Listing not found"], "title": "Detail", "type": "string"}


def test_empty_map_changes_nothing(app: FastAPI) -> None:
    schema = app.openapi()
    snapshot = copy.deepcopy(schema)
    report = fastapi_errata.document(app, ErrorMap(), schema=schema)
    assert schema == snapshot
    assert report.operations == 0


def test_schema_without_components(error_map: ErrorMap) -> None:
    app = FastAPI()
    app.include_router(reports)
    schema = {
        "openapi": "3.1.0",
        "info": {"title": "x", "version": "1"},
        "paths": {"/reports/{report_id}": {"get": {}}},
    }
    fastapi_errata.document(app, error_map, schema=schema)
    assert schema["paths"]["/reports/{report_id}"]["get"]["responses"]["404"]["description"] == "Report not found"
    assert "components" not in schema  # inline errors only


def _openapi_31_validator() -> Any:
    """The official OAS 3.1 JSON Schema, as bundled by openapi-spec-validator, applied with jsonschema.

    The package itself is not imported: its settings module pulls in pydantic-settings, which is irrelevant here.
    """
    spec = importlib.util.find_spec("openapi_spec_validator")
    if spec is None or spec.origin is None:
        pytest.skip("openapi-spec-validator is not installed")
    meta = json.loads((Path(spec.origin).parent / "resources/schemas/v3.1/schema.json").read_text())
    return jsonschema.validators.validator_for(meta)(meta)


def test_documented_schema_is_valid_openapi(app: FastAPI, error_map: ErrorMap) -> None:
    validator = _openapi_31_validator()
    validator.validate(app.openapi())  # the baseline FastAPI produces
    schema = documented(app, error_map)
    validator.validate(json.loads(json.dumps(schema)))
    broken = copy.deepcopy(schema)
    broken["paths"]["/listings"]["get"]["responses"]["400"] = {"content": {}}  # no description
    with pytest.raises(jsonschema.ValidationError):
        validator.validate(broken)


def test_class_references_come_before_inline_schemas() -> None:
    app = FastAPI()

    @app.get("/thing")
    async def thing() -> None: ...

    map_with_inline_first = ErrorMap(
        [
            ErrorInfo(404, detail=None),
            ErrorInfo(404, module="m", name="Gone", detail="Gone", code=None),
        ],
        {f"{__name__}:test_class_references_come_before_inline_schemas.<locals>.thing": [0, 1]},
    )
    schema = app.openapi()
    fastapi_errata.document(app, map_with_inline_first, schema=schema)
    response = schema["paths"]["/thing"]["get"]["responses"]["404"]
    assert body(response) == {"anyOf": [ref("Gone"), inline(None)]}
    assert response["description"] == "Gone"


# Merging by meaning


def endpoint_key(app: FastAPI, path: str) -> str:
    (route,) = [route for route in app.routes if getattr(route, "path", None) == path]
    endpoint = route.endpoint  # type: ignore[attr-defined]
    return f"{endpoint.__module__}:{endpoint.__qualname__}"


def referenced(schema: dict[str, Any]) -> set[str]:
    text = json.dumps(schema["paths"])
    return {name for name in schema.get("components", {}).get("schemas", {}) if f'"{REF_PREFIX}{name}"' in text}


class Gone(BaseModel):
    detail: Literal["Gone"]
    code: Literal["GONE"]


class Locked(BaseModel):
    """A docstring Pydantic copies into the component's description."""

    detail: Literal["Locked"]
    code: Literal["LOCKED"]


class GoneOrLocked(RootModel[Gone | Locked]):
    pass


class LockedBody(BaseModel):
    """Same body as the `Locked` error, under another name."""

    detail: Literal["Locked"]
    code: Literal["LOCKED"]


class LockedBodyOrGone(RootModel[LockedBody | Gone]):
    pass


CONFLICTS = [
    ErrorInfo(409, module="app.errors", name="Expired", detail="Expired", code="EXPIRED"),
    ErrorInfo(409, module="app.errors", name="Gone", detail="Gone", code="GONE"),
    ErrorInfo(409, module="app.errors", name="Locked", detail="Locked", code="LOCKED"),
]


def union_app(model: type[BaseModel] | Any) -> tuple[FastAPI, ErrorMap, dict[str, Any]]:
    app = FastAPI()

    @app.delete("/things/{thing_id}", responses={409: {"model": model, "description": "Cannot delete"}})
    async def delete_thing(thing_id: int) -> None: ...

    schema = app.openapi()
    return app, ErrorMap(CONFLICTS, {endpoint_key(app, "/things/{thing_id}"): [1, 2]}), schema


@pytest.mark.parametrize("model", [GoneOrLocked, LockedBodyOrGone])
def test_members_of_a_hand_written_union_are_not_added_again(model: Any) -> None:
    app, error_map, schema = union_app(model)
    before = copy.deepcopy(schema)
    report = fastapi_errata.document(app, error_map, schema=schema)
    assert schema == before
    assert (report.operations, report.components) == (0, ())


@pytest.mark.parametrize("model", [GoneOrLocked, LockedBodyOrGone])
def test_new_error_is_added_next_to_a_hand_written_union(model: Any) -> None:
    app, error_map, schema = union_app(model)
    error_map = ErrorMap(error_map.errors, {endpoint_key(app, "/things/{thing_id}"): [0, 1, 2]})
    report = fastapi_errata.document(app, error_map, schema=schema)
    response = schema["paths"]["/things/{thing_id}"]["delete"]["responses"]["409"]
    assert response == {
        "description": "Cannot delete",
        "content": {"application/json": {"schema": {"anyOf": [ref(model.__name__), ref("Expired")]}}},
    }
    # Only what is referenced is added: `Locked` is never written when the union already says it as `LockedBody`.
    assert report.components == ("Expired",)
    assert set(report.components) <= referenced(schema)


def test_union_walk_survives_reference_cycles() -> None:
    app, error_map, schema = union_app(GoneOrLocked)
    components = schema["components"]["schemas"]
    components["GoneOrLocked"] = {"anyOf": [ref("Loop"), ref("Gone")]}
    components["Loop"] = {"oneOf": [ref("GoneOrLocked"), ref("Loop"), ref("Missing")]}
    fastapi_errata.document(app, error_map, schema=schema)
    found = body(schema["paths"]["/things/{thing_id}"]["delete"]["responses"]["409"])
    assert found == {"anyOf": [ref("GoneOrLocked"), ref("Locked")]}


def test_response_given_as_a_ref_is_left_alone(app: FastAPI, error_map: ErrorMap) -> None:
    schema = app.openapi()
    shared = {"$ref": "#/components/responses/NotFound"}
    schema["paths"]["/listings/{listing_id}"]["get"]["responses"]["404"] = shared
    schema["components"]["responses"] = {"NotFound": {"description": "Not found"}}
    report = fastapi_errata.document(app, error_map, schema=schema)
    assert schema["paths"]["/listings/{listing_id}"]["get"]["responses"]["404"] == shared
    assert report.skipped_refs == 1
    assert "skipped_refs=1" in repr(report)
    _openapi_31_validator().validate(json.loads(json.dumps(schema)))


def test_response_given_as_a_ref_can_be_replaced(app: FastAPI, error_map: ErrorMap) -> None:
    schema = app.openapi()
    schema["paths"]["/listings/{listing_id}"]["get"]["responses"]["404"] = {"$ref": "#/components/responses/X"}
    report = fastapi_errata.document(app, error_map, schema=schema, on_conflict="replace")
    assert body(schema["paths"]["/listings/{listing_id}"]["get"]["responses"]["404"]) == ref("ListingNotFound")
    assert report.skipped_refs == 0


def test_openapi_30_reuses_components_pydantic_wrote_with_const(app: FastAPI, error_map: ErrorMap) -> None:
    schema = app.openapi()
    schema["openapi"] = "3.0.3"
    hand_written = copy.deepcopy(schema["components"]["schemas"]["PermissionDenied"])
    assert hand_written["properties"]["detail"]["const"] == "Permission denied"  # Pydantic ignores the version
    fastapi_errata.document(app, error_map, schema=schema)
    components = schema["components"]["schemas"]
    assert components["PermissionDenied"] == hand_written
    assert not [name for name in components if name.startswith("PermissionDenied") and name != "PermissionDenied"]
    assert body(responses(schema, "/listings/{listing_id}/lock", "post")["403"]) == ref("PermissionDenied")
    # What errata writes itself is in the 3.0 form.
    assert components["ListingNotFound"]["properties"]["code"]["enum"] == ["LISTING_NOT_FOUND"]


@pytest.mark.parametrize("on_conflict", ["merge", "keep", "replace"])
def test_no_orphaned_components(app: FastAPI, error_map: ErrorMap, on_conflict: Any) -> None:
    schema = app.openapi()
    report = fastapi_errata.document(app, error_map, schema=schema, on_conflict=on_conflict)
    assert report.components
    assert set(report.components) <= referenced(schema)


def test_keep_does_not_add_the_components_of_kept_statuses() -> None:
    app, error_map, schema = union_app(LockedBodyOrGone)
    report = fastapi_errata.document(app, error_map, schema=schema, on_conflict="keep")
    assert report.components == ()
    assert "Locked" not in schema["components"]["schemas"]


def test_component_names_never_contain_module_paths(app: FastAPI, error_map: ErrorMap) -> None:
    schema = documented(app, error_map)
    added = set(schema["components"]["schemas"]) - set(app_without_errata_components())
    assert added
    assert not [name for name in added if "sample_app" in name or "__" in name or "." in name]


def app_without_errata_components() -> dict[str, Any]:
    return create_app().openapi()["components"]["schemas"]  # type: ignore[no-any-return]


def test_name_suffixes_are_deterministic_and_skip_taken_names() -> None:
    app = FastAPI()

    @app.get("/a")
    async def first() -> None: ...

    errors = [
        ErrorInfo(404, module="a", name="NotFound", detail="A missing", code=None),
        ErrorInfo(404, module="b", name="NotFound", detail="B missing", code=None),
        ErrorInfo(404, module="c", name="Outer.NotFound", detail="C missing", code=None),
    ]
    error_map = ErrorMap(errors, {endpoint_key(app, "/a"): [0, 1, 2]})
    schema = app.openapi()
    schema.setdefault("components", {})["schemas"] = {"NotFound2": {"type": "string"}}
    fastapi_errata.document(app, error_map, schema=schema)
    components = schema["components"]["schemas"]
    assert [components[name]["properties"]["detail"]["const"] for name in ("NotFound", "NotFound3", "NotFound4")] == [
        "A missing",
        "B missing",
        "C missing",
    ]
    assert components["NotFound2"] == {"type": "string"}


@pytest.mark.parametrize(
    ("left", "right", "same"),
    [
        ({"const": "x", "type": "string"}, {"enum": ["x"], "type": "string"}, True),
        ({"enum": ["a", "b"]}, {"enum": ["b", "a"]}, True),
        ({"enum": ["a", "b"]}, {"enum": ["a"]}, False),
        ({"title": "A", "description": "doc", "type": "object"}, {"title": "B", "type": "object"}, True),
        ({"required": ["detail", "code"]}, {"required": ["code", "detail"]}, True),
        (
            {"properties": {"detail": {"const": "x", "title": "Detail"}}},
            {"properties": {"detail": {"enum": ["x"], "title": "Message", "examples": ["y"]}}},
            True,
        ),
        # A property *named* `title` is data, not an annotation.
        ({"properties": {"title": {"type": "string"}}}, {"properties": {}}, False),
        ({"const": {"title": "a"}}, {"const": {"title": "b"}}, False),
        ({"anyOf": [{"type": "string"}, {"type": "null"}]}, {"anyOf": [{"type": "null"}, {"type": "string"}]}, True),
        ({"const": "x"}, {"const": "y"}, False),
    ],
)
def test_schemas_compare_by_meaning(left: dict[str, Any], right: dict[str, Any], same: bool) -> None:
    assert _same_body(left, right) is same


# detail_hint


HINTED = ErrorInfo(
    422, module="app.errors", name="InvalidInput", detail=None, code="INVALID_INPUT", detail_hint="Invalid input"
)


def hinted_app(*errors: ErrorInfo, version: str = "3.1.0") -> dict[str, Any]:
    app = FastAPI()

    @app.post("/inputs")
    async def submit() -> None: ...

    schema = app.openapi()
    schema["openapi"] = version
    error_map = ErrorMap(list(errors), {endpoint_key(app, "/inputs"): list(range(len(errors)))})
    fastapi_errata.document(app, error_map, schema=schema, on_conflict="replace")
    return schema


def test_detail_hint_is_an_example_and_a_description_prefix() -> None:
    schema = hinted_app(HINTED)
    assert schema["components"]["schemas"]["InvalidInput"]["properties"]["detail"] == {
        "title": "Detail",
        "type": "string",
        "examples": ["Invalid input"],
    }
    assert schema["paths"]["/inputs"]["post"]["responses"]["422"]["description"] == "Invalid input…"
    _openapi_31_validator().validate(json.loads(json.dumps(schema)))


def test_detail_hint_in_a_list_carries_the_code() -> None:
    other = ErrorInfo(422, module="app.errors", name="TooLong", detail="Too long", code="TOO_LONG")
    schema = hinted_app(HINTED, other)
    assert schema["paths"]["/inputs"]["post"]["responses"]["422"]["description"] == (
        "- **INVALID_INPUT**: Invalid input…\n- **TOO_LONG**: Too long"
    )


def test_detail_hint_under_openapi_30() -> None:
    schema = hinted_app(HINTED, version="3.0.3")
    assert schema["components"]["schemas"]["InvalidInput"]["properties"]["detail"] == {
        "title": "Detail",
        "type": "string",
        "example": "Invalid input",
    }


def test_inline_error_with_hint() -> None:
    schema = hinted_app(ErrorInfo(422, detail=None, detail_hint="Bad"))
    detail = body(schema["paths"]["/inputs"]["post"]["responses"]["422"])["properties"]["detail"]
    assert detail == {"title": "Detail", "type": "string", "examples": ["Bad"]}
