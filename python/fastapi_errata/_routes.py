"""The runtime half of the join: which operations the app has, and which callables run for each.

FastAPI and Starlette are imported lazily and only for `isinstance` checks against the classes FastAPI itself uses;
everything else is read by attribute, so the host application's FastAPI version is the one that counts.
"""

import functools
import inspect
from collections.abc import Callable, Iterator
from typing import Any

#: Longest `functools.partial` / `__wrapped__` chain followed from one callable.
MAX_UNWRAP = 32
#: Deepest dependency tree walked; FastAPI's own trees are a handful of levels.
MAX_DEPTH = 256


def iter_api_routes(app: Any) -> Iterator[Any]:
    """Yield each API route of `app` with its effective path, methods, schema flag and dependant tree.

    Mirrors what `fastapi.openapi.utils.get_openapi` iterates over. Lazily included routers (FastAPI ≥ 0.140
    keeps `_IncludedRouter` nodes in `app.routes`) are expanded by FastAPI's own `routing.iter_route_contexts`,
    whose items expose the effective attributes of the route in its inclusion context; on classic FastAPI, where
    `include_router` flattens copies into `app.routes`, the list is used as is. Only `APIRoute`s are kept, which is
    what `_get_api_route_for_openapi` does: Starlette routes, websockets and mounts never reach `paths`.
    """
    routes = list(getattr(app, "routes", None) or ())
    try:
        from fastapi import routing  # noqa: PLC0415 - imported on first use only
    except ImportError:  # pragma: no cover - an app without FastAPI has no API routes to document
        return
    api_route = routing.APIRoute
    iter_contexts: Callable[[list[Any]], Iterator[Any]] | None = getattr(routing, "iter_route_contexts", None)
    if iter_contexts is None:
        for route in routes:
            if isinstance(route, api_route):
                yield route
        return
    for context in iter_contexts(routes):
        original = getattr(context, "original_route", context)
        if isinstance(original, api_route):
            yield context


def iter_operations(app: Any) -> Iterator[tuple[str, str, Any]]:
    """Yield `(path_format, lower-case method, route)` for every route FastAPI would put in the schema."""
    for route in iter_api_routes(app):
        if not getattr(route, "include_in_schema", True):
            continue
        path = getattr(route, "path_format", None)
        methods = getattr(route, "methods", None)
        if not isinstance(path, str) or not methods:
            continue
        for method in sorted(methods):
            yield path, method.lower(), route


def iter_callables(route: Any) -> list[Any]:
    """The endpoint and every `call` in the route's dependant tree, de-duplicated by identity, in tree order.

    The tree is walked iteratively with a visited set, so shared sub-dependencies are visited once and a cyclic or
    pathological tree cannot recurse without bound.
    """
    found: list[Any] = []
    seen_calls: set[int] = set()

    def add(call: Any) -> None:
        if call is not None and id(call) not in seen_calls:
            seen_calls.add(id(call))
            found.append(call)

    add(getattr(route, "endpoint", None))
    root = getattr(route, "dependant", None)
    if root is None:
        return found
    seen_nodes: set[int] = set()
    stack: list[tuple[Any, int]] = [(root, 0)]
    while stack:
        node, depth = stack.pop()
        if id(node) in seen_nodes or depth > MAX_DEPTH:
            continue
        seen_nodes.add(id(node))
        add(getattr(node, "call", None))
        children = getattr(node, "dependencies", None) or ()
        stack.extend((child, depth + 1) for child in reversed(list(children)))
    return found


def _qualified(owner: Any) -> str | None:
    module = getattr(owner, "__module__", None)
    qualname = getattr(owner, "__qualname__", None)
    if isinstance(module, str) and isinstance(qualname, str):
        return f"{module}:{qualname}"
    return None


def callable_key(obj: Any) -> str | None:
    """The map key under which the scanner lists what calling `obj` runs, or `None` for a non-Python callable.

    Bound methods are keyed by the class of the object they are bound to (or the class itself, for a classmethod)
    and the method's `__name__`, not by `__func__.__qualname__`: the scanner lists inherited methods under every
    class that exposes them, so the receiver's class is the precise key.
    """
    if inspect.ismethod(obj):
        receiver = obj.__self__
        owner = receiver if isinstance(receiver, type) else type(receiver)
        prefix = _qualified(owner)
        name = getattr(obj, "__name__", None)
        return f"{prefix}.{name}" if prefix and isinstance(name, str) else None
    if isinstance(obj, type):
        prefix = _qualified(obj)
        return f"{prefix}.__init__" if prefix else None
    if inspect.isfunction(obj):
        return _qualified(obj)
    if inspect.isbuiltin(obj) or isinstance(obj, functools.partial):
        return None
    prefix = _qualified(type(obj))
    return f"{prefix}.__call__" if prefix else None


def callable_keys(obj: Any) -> list[str]:
    """Keys of `obj` and of every layer under it: `functools.partial.func` and `__wrapped__`, bounded.

    Every layer is looked up, not only the innermost: a decorator's wrapper runs on the request path too, and when
    it was not built with `functools.wraps` its own key is the one the scanner knows.
    """
    keys: list[str] = []
    seen: set[int] = set()
    current: Any = obj
    for _ in range(MAX_UNWRAP):
        if current is None or id(current) in seen:
            break
        seen.add(id(current))
        if isinstance(current, functools.partial):
            current = current.func
            continue
        key = callable_key(current)
        if key is not None and key not in keys:
            keys.append(key)
        if inspect.ismethod(current):
            # A bound method forwards attribute reads to its function; unwrap that function, keyed as a function.
            wrapped = getattr(current.__func__, "__wrapped__", None)
        else:
            wrapped = inspect.getattr_static(current, "__wrapped__", None)
        current = wrapped if callable(wrapped) else None
    return keys
