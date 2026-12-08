"""Route enumeration: the same operations, effective paths and dependency trees FastAPI uses for OpenAPI."""

from types import SimpleNamespace
from typing import Any

from fastapi import FastAPI

from fastapi_errata._routes import callable_keys, iter_callables, iter_operations

OPERATIONS = {
    ("/listings", "get"),
    ("/listings/{listing_id}", "get"),
    ("/listings/{listing_id}/lock", "post"),
    ("/admin/users/{user_id}", "get"),
    ("/admin/listings/{listing_id}", "delete"),
    ("/admin/v1/reports/{report_id}", "get"),
    ("/invoices/{invoice_id}", "get"),
    ("/oauth/callback", "get"),
}


def keys_of(app: FastAPI, path: str, method: str) -> set[str]:
    routes = [route for p, m, route in iter_operations(app) if (p, m) == (path, method)]
    assert len(routes) == 1
    return {key for call in iter_callables(routes[0]) for key in callable_keys(call)}


def test_operations_match_the_generated_schema(app: FastAPI) -> None:
    operations = {(path, method) for path, method, _ in iter_operations(app)}
    assert operations == OPERATIONS
    schema = app.openapi()
    assert {(path, method) for path, item in schema["paths"].items() for method in item} == OPERATIONS


def test_hidden_routes_and_non_api_routes_are_skipped(app: FastAPI) -> None:
    paths = {path for path, _, _ in iter_operations(app)}
    assert "/listings/internal/stats" not in paths
    assert "/hidden/stats" not in paths
    assert not {"/health", "/static", "/ws", "/openapi.json", "/docs"} & paths


def test_router_level_dependency_and_partial(app: FastAPI) -> None:
    keys = keys_of(app, "/listings/{listing_id}", "get")
    assert keys == {
        "sample_app.routers.listings:read_listing",
        "sample_app.dependencies:rate_limit",
        "sample_app.dependencies:provide_listing",
        "sample_app.dependencies:AuthDependency.__call__",
    }


def test_include_level_dependency_reaches_nested_router(app: FastAPI) -> None:
    keys = keys_of(app, "/admin/v1/reports/{report_id}", "get")
    assert keys == {"sample_app.routers.admin:get_report", "sample_app.dependencies:AdminAuthDependency.__call__"}


def test_class_classmethod_and_bound_method_dependencies(app: FastAPI) -> None:
    keys = keys_of(app, "/listings", "get")
    assert keys == {
        "sample_app.routers.listings:list_listings",
        "sample_app.dependencies:rate_limit",
        "sample_app.dependencies:Pagination.__init__",
        "sample_app.services.listings:ListingService.parse_sort",
        "sample_app.services.listings:ListingService.check_quota",
    }


def test_decorated_endpoint_and_nested_chain(app: FastAPI) -> None:
    keys = keys_of(app, "/listings/{listing_id}/lock", "post")
    assert keys == {
        "sample_app.routers.listings:lock_listing_endpoint",
        "sample_app.dependencies:rate_limit",
        "sample_app.dependencies:provide_owned_listing",
        "sample_app.dependencies:provide_listing",
        "sample_app.dependencies:AuthDependency.__call__",
    }


def test_shared_dependency_is_visited_once(app: FastAPI) -> None:
    route = next(route for p, _, route in iter_operations(app) if p == "/listings/{listing_id}/lock")
    calls = iter_callables(route)
    assert len(calls) == len({id(call) for call in calls})


def test_cyclic_dependant_tree_terminates() -> None:
    def endpoint() -> None: ...

    def dependency() -> None: ...

    child: Any = SimpleNamespace(call=dependency, dependencies=[])
    root: Any = SimpleNamespace(call=endpoint, dependencies=[child, child])
    child.dependencies.append(root)
    route = SimpleNamespace(endpoint=endpoint, dependant=root)
    assert iter_callables(route) == [endpoint, dependency]


def test_route_without_dependant() -> None:
    def endpoint() -> None: ...

    assert iter_callables(SimpleNamespace(endpoint=endpoint)) == [endpoint]
