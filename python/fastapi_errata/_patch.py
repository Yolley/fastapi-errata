"""The join and the patch: error map joined with the live routes → error responses in the OpenAPI document.

The work is done in two phases so that a failure can never leave a half-patched schema behind. Planning reads the
app and the schema and builds every new object; nothing reachable from the schema is mutated. Applying is a short
list of dictionary assignments that cannot fail. No part of the schema is copied deeply: merged responses are
shallow copies along the one path that changes (`response → content → media type`).
"""

import http
import json
import re
from collections import ChainMap
from collections.abc import Iterable, Iterator, Mapping, Sequence
from typing import Any, Literal

from fastapi_errata._model import ErrorInfo, ErrorMap
from fastapi_errata._patterns import Matcher, compile_patterns
from fastapi_errata._routes import callable_keys, iter_callables, iter_operations

OnConflict = Literal["merge", "keep", "replace"]
ON_CONFLICT: frozenset[str] = frozenset({"merge", "keep", "replace"})

REF_PREFIX = "#/components/schemas/"
MEDIA_TYPE = "application/json"
#: What a component name may contain (OpenAPI 3.1 §4.8.7.1).
_UNSAFE_NAME = re.compile(r"[^A-Za-z0-9._-]+")
#: Descriptions FastAPI writes when the route author gave none: they may be replaced by a better one.
_GENERIC_DESCRIPTIONS = frozenset({"", "Additional Response", "Successful Response"})
#: `NotFound2` … `NotFound999`; a map with a thousand distinct classes of one name is not a real map.
MAX_NAME_SUFFIX = 1000

# Schema comparison by meaning (`_meaning`).
_ANNOTATIONS = frozenset({"title", "description", "examples", "example", "$comment"})
_SCHEMA_MAPS = frozenset({"properties", "patternProperties", "$defs", "definitions", "dependentSchemas"})
_UNORDERED_SCHEMA_LISTS = frozenset({"anyOf", "oneOf"})
_ORDERED_SCHEMA_LISTS = frozenset({"allOf", "prefixItems"})
_SUBSCHEMAS = frozenset(
    {"items", "additionalProperties", "not", "if", "then", "else", "contains", "propertyNames", "additionalItems"}
)
_UNION_KEYS = frozenset({"anyOf", "oneOf", "discriminator"})
MAX_SCHEMA_DEPTH = 64
#: Bounds of the walk into referenced union components.
MAX_UNION_DEPTH = 8
MAX_UNION_NODES = 256


class Report:
    """What `document` changed.

    Attributes:
        operations: Operations that received or extended at least one error response.
        responses: Response entries written (one per operation and status code).
        components: Names of the `components.schemas` entries added, sorted.
        errors: Distinct errors documented somewhere in the schema.
        skipped_refs: Responses left alone because they are a `$ref` to a shared response object: content next to
            a `$ref` is invalid, and the shared object is not this operation's to change.
    """

    __slots__ = ("components", "errors", "operations", "responses", "skipped_refs")

    def __init__(
        self,
        operations: int = 0,
        responses: int = 0,
        components: Sequence[str] = (),
        errors: int = 0,
        skipped_refs: int = 0,
    ) -> None:
        self.operations = operations
        self.responses = responses
        self.components = tuple(components)
        self.errors = errors
        self.skipped_refs = skipped_refs

    def __repr__(self) -> str:
        return (
            f"Report(operations={self.operations}, responses={self.responses}, "
            f"components={len(self.components)}, errors={self.errors}, skipped_refs={self.skipped_refs})"
        )


def reason_phrase(status: int) -> str:
    """The standard reason phrase of `status`, as FastAPI would use it; `"Error"` for an unknown code."""
    try:
        return http.HTTPStatus(status).phrase
    except ValueError:
        return "Error"


def _is_generic_description(description: Any, status: str) -> bool:
    if not isinstance(description, str) or description in _GENERIC_DESCRIPTIONS:
        return True
    return status.isdigit() and description == reason_phrase(int(status))


def _string_schema(value: str | None, *, use_const: bool, hint: str | None = None) -> dict[str, Any]:
    """A string field: constant when `value` is known, else free, with `hint` as an example in the version's form."""
    if value is None:
        schema: dict[str, Any] = {"title": "Detail", "type": "string"}
        if hint is not None:
            if use_const:
                schema["examples"] = [hint]
            else:
                schema["example"] = hint
        return schema
    if use_const:
        return {"const": value, "title": "Detail", "type": "string"}
    return {"enum": [value], "title": "Detail", "type": "string"}


def _body_schema(detail: dict[str, Any], code: str | None, title: str | None, *, use_const: bool) -> dict[str, Any]:
    """The error body, laid out the way Pydantic renders a model with `detail` and `code` literal fields."""
    properties: dict[str, Any] = {"detail": detail}
    required = ["detail"]
    if code is not None:
        code_schema = _string_schema(code, use_const=use_const)
        code_schema["title"] = "Code"
        properties["code"] = code_schema
        required.append("code")
    schema: dict[str, Any] = {"properties": properties, "required": required}
    if title is not None:
        schema["title"] = title
    schema["type"] = "object"
    return schema


def _error_body(error: ErrorInfo, title: str | None, *, use_const: bool) -> dict[str, Any]:
    detail = _string_schema(error.detail, use_const=use_const, hint=error.detail_hint)
    return _body_schema(detail, error.code, title, use_const=use_const)


def _short_name(error: ErrorInfo) -> str:
    return (error.name or "").rpartition(".")[2]


def _component_candidates(error: ErrorInfo) -> Iterator[str]:
    """Names to try, in order: the class name, then the class name with a numeric suffix.

    Never a module path: the internal layout of the project must not leak into a public document.
    """
    short = _UNSAFE_NAME.sub("_", _short_name(error)) or "Error"
    yield short
    for suffix in range(2, MAX_NAME_SUFFIX):
        yield f"{short}{suffix}"
    raise ValueError(f"no free component name for {error.qualified_name}")


# Meaning of a schema


def _json_key(value: Any) -> str:
    return json.dumps(value, sort_keys=True, separators=(",", ":"), ensure_ascii=False, default=repr)


def _meaning(schema: Any, depth: int = 0) -> Any:
    """`schema` reduced to what it says about a body, for comparison only.

    Annotations (`title`, `description`, examples) are dropped at every level, a one-value `enum` becomes the
    `const` it is equivalent to, and lists whose order means nothing (`required`, `enum`, `anyOf`, `oneOf`) are
    sorted. Property names, `const` and `enum` values are data and are kept as they are.
    """
    if not isinstance(schema, dict) or depth > MAX_SCHEMA_DEPTH:
        return schema
    result: dict[str, Any] = {}
    for key, value in schema.items():
        if key in _ANNOTATIONS:
            continue
        if key == "enum" and isinstance(value, list) and len(value) == 1:
            result["const"] = value[0]
        elif key in ("enum", "required") and isinstance(value, list):
            result[key] = sorted(value, key=_json_key)
        elif key in _SCHEMA_MAPS and isinstance(value, dict):
            result[key] = {name: _meaning(item, depth + 1) for name, item in value.items()}
        elif key in _UNORDERED_SCHEMA_LISTS and isinstance(value, list):
            result[key] = sorted((_meaning(item, depth + 1) for item in value), key=_json_key)
        elif key in _ORDERED_SCHEMA_LISTS and isinstance(value, list):
            result[key] = [_meaning(item, depth + 1) for item in value]
        elif key in _SUBSCHEMAS:
            result[key] = _meaning(value, depth + 1)
        else:
            result[key] = value
    return result


def _meaning_key(schema: Any) -> str:
    return _json_key(_meaning(schema))


def _ref_name(schema: Any) -> str | None:
    if isinstance(schema, dict):
        ref = schema.get("$ref")
        if isinstance(ref, str) and ref.startswith(REF_PREFIX):
            return ref[len(REF_PREFIX) :]
    return None


def _union_members(schema: dict[str, Any]) -> list[Any]:
    """The alternatives of `schema` when it is nothing but a union (`AOrB` = `anyOf` of `A` and `B`), else `[]`."""
    if not set(schema) - _ANNOTATIONS <= _UNION_KEYS:
        return []
    members: list[Any] = []
    for key in ("anyOf", "oneOf"):
        value = schema.get(key)
        if isinstance(value, list):
            members.extend(value)
    return members


class _Schemas:
    """Schema comparison by meaning, with `$ref`s to `components.schemas` resolved."""

    __slots__ = ("components",)

    def __init__(self, components: Mapping[str, Any]) -> None:
        self.components = components

    def covered(self, schema: Any) -> set[str]:
        """Meaning keys of `schema` and of everything it stands for.

        That is the schema itself, the target of a reference, and every member of a union, followed through
        references into further unions. The walk is bounded in depth and size, and visits each component once,
        so a reference cycle ends it.
        """
        found: set[str] = set()
        seen: set[str] = set()
        stack: list[tuple[Any, int]] = [(schema, 0)]
        visited = 0
        while stack and visited < MAX_UNION_NODES:
            node, depth = stack.pop()
            visited += 1
            if not isinstance(node, dict):
                continue
            found.add(_meaning_key(node))
            if depth >= MAX_UNION_DEPTH:
                continue
            name = _ref_name(node)
            if name is not None:
                if name not in seen and name in self.components:
                    seen.add(name)
                    stack.append((self.components[name], depth + 1))
                continue
            stack.extend((member, depth + 1) for member in reversed(_union_members(node)))
        return found

    def stands_for(self, schema: dict[str, Any]) -> set[str]:
        """Meaning keys of a schema errata writes: itself and, for a reference, its target."""
        keys = {_meaning_key(schema)}
        name = _ref_name(schema)
        if name is not None and name in self.components:
            keys.add(_meaning_key(self.components[name]))
        return keys


def _same_body(existing: Any, schema: dict[str, Any]) -> bool:
    """Whether a component already in the document describes the same body as `schema`, by meaning."""
    return isinstance(existing, dict) and _meaning_key(existing) == _meaning_key(schema)


def _allocate_components(
    errors: Sequence[ErrorInfo], indices: Iterable[int], existing: Mapping[str, Any], *, use_const: bool
) -> tuple[dict[int, str], dict[str, dict[str, Any]]]:
    """Component name of every class error in `indices`, and the components to add.

    Names are handed out in map order, so the result does not depend on route order. A name already in the
    document is reused when its schema means the same, and skipped for the next candidate when it does not.
    """
    names: dict[int, str] = {}
    added: dict[str, dict[str, Any]] = {}
    for index in sorted(indices):
        error = errors[index]
        if error.is_inline:
            continue
        schema = _error_body(error, _short_name(error), use_const=use_const)
        for candidate in _component_candidates(error):
            current = added.get(candidate, existing.get(candidate))
            if current is None:
                added[candidate] = schema
            elif not _same_body(current, schema):
                continue
            names[index] = candidate
            break
    return names, added


def _detail_text(error: ErrorInfo) -> str | None:
    """The detail as prose: the constant, else the hint marked as the start of a longer message."""
    if error.detail is not None:
        return error.detail
    if error.detail_hint is not None:
        return f"{error.detail_hint}…"
    return None


def _line(error: ErrorInfo) -> str | None:
    detail = _detail_text(error)
    if error.code is not None and detail is not None:
        return f"**{error.code}**: {detail}"
    if error.code is not None:
        return f"**{error.code}**"
    if detail is not None:
        return detail
    return _short_name(error) or None


def _status_schemas(
    errors: Sequence[ErrorInfo], names: Mapping[int, str], indices: Sequence[int], *, use_const: bool
) -> list[dict[str, Any]]:
    """Schemas of one status, deterministic: class references in map order, then inline errors.

    Inline errors whose only content is a constant detail are folded into one schema (an `enum` when there are
    several): they differ in nothing else, and one alternative per message would bloat the `anyOf`.
    """
    schemas: list[dict[str, Any]] = []
    folded: list[str] = []
    # The map sorts inline errors (module `null`) before classes; a stable sort puts the classes first instead.
    for index in sorted(indices, key=lambda position: errors[position].is_inline):
        error = errors[index]
        if not error.is_inline:
            schema: dict[str, Any] = {"$ref": REF_PREFIX + names[index]}
        elif error.detail is not None and error.code is None:
            if error.detail not in folded:
                folded.append(error.detail)
            continue
        else:
            schema = _error_body(error, None, use_const=use_const)
        if schema not in schemas:
            schemas.append(schema)
    if len(folded) == 1:
        schemas.append(_body_schema(_string_schema(folded[0], use_const=use_const), None, None, use_const=use_const))
    elif folded:
        detail = {"enum": sorted(folded), "title": "Detail", "type": "string"}
        schemas.append(_body_schema(detail, None, None, use_const=use_const))
    return schemas


def _status_description(status: int, errors: Sequence[ErrorInfo], indices: Sequence[int]) -> str:
    """One error: its detail. Several: a markdown list, classes first. Nothing to say: the reason phrase."""
    ordered = [errors[index] for index in indices if not errors[index].is_inline]
    ordered.extend(errors[index] for index in indices if errors[index].is_inline)
    if len(ordered) == 1:
        return _detail_text(ordered[0]) or reason_phrase(status)
    lines: list[str] = []
    for error in ordered:
        line = _line(error)
        if line is not None and line not in lines:
            lines.append(line)
    if len(lines) <= 1:
        return lines[0] if lines else reason_phrase(status)
    return "\n".join(f"- {line}" for line in lines)


def _schema_alternatives(schema: Any) -> list[Any]:
    if not isinstance(schema, dict) or not schema:
        return []
    alternatives = schema.get("anyOf")
    if len(schema) == 1 and isinstance(alternatives, list):
        return list(alternatives)
    return [schema]


def _merged_response(
    existing: dict[str, Any], status: str, schemas: list[dict[str, Any]], description: str, known: _Schemas
) -> tuple[dict[str, Any] | None, list[dict[str, Any]]]:
    """`existing` extended with the `schemas` it does not already say, as a new object, and those schemas.

    The response is `None` when nothing changes. A schema counts as already said when it means the same as the
    existing schema, as one of its alternatives, or as a member of a union component one of them refers to.
    """
    content = existing.get("content")
    content = content if isinstance(content, dict) else {}
    media = content.get(MEDIA_TYPE)
    media = media if isinstance(media, dict) else {}
    current = media.get("schema")
    combined = _schema_alternatives(current)
    covered = known.covered(current) if combined else set()
    added: list[dict[str, Any]] = []
    for schema in schemas:
        meaning = known.stands_for(schema)
        if meaning & covered:
            continue
        covered |= meaning
        combined.append(schema)
        added.append(schema)
    old_description = existing.get("description")
    new_description = description if _is_generic_description(old_description, status) else old_description
    if not added and old_description == new_description:
        return None, []
    merged_schema = combined[0] if len(combined) == 1 else {"anyOf": combined}
    response = dict(existing)
    response["description"] = new_description
    if added:
        response["content"] = {**content, MEDIA_TYPE: {**media, "schema": merged_schema}}
    return response, added


def _response_order(key: str) -> tuple[int, int, str]:
    if key.isdigit():
        return (0, int(key), key)
    if len(key) == 3 and key[0].isdigit() and key[1:].upper() == "XX":
        return (1, int(key[0]), key)
    return (2, 0, key)


class _Planner:
    """Plans the responses of each operation; reads the schema, never writes it."""

    __slots__ = ("errors", "known", "names", "on_conflict", "use_const", "written")

    def __init__(
        self,
        errors: Sequence[ErrorInfo],
        names: Mapping[int, str],
        known: _Schemas,
        on_conflict: str,
        *,
        use_const: bool,
    ) -> None:
        self.errors = errors
        self.names = names
        self.known = known
        self.on_conflict = on_conflict
        self.use_const = use_const
        #: Component names referenced by what will be written; components nothing refers to are not added.
        self.written: set[str] = set()

    def operation(
        self, responses: dict[str, Any], indices: Sequence[int], plan: "_Plan"
    ) -> tuple[dict[str, Any] | None, list[int]]:
        """The operation's new `responses` (status codes in order) and the errors it documents; `None` if unchanged.

        A response that is a `$ref` is left alone (counted in `plan.skipped_refs`) unless `on_conflict` is
        `"replace"`: merging content next to a `$ref` is invalid, and the referenced object is shared.
        """
        by_status: dict[int, list[int]] = {}
        for index in indices:
            by_status.setdefault(self.errors[index].status, []).append(index)
        updated = dict(responses)
        documented: list[int] = []
        for status in sorted(by_status):
            status_key = str(status)
            schemas = _status_schemas(self.errors, self.names, by_status[status], use_const=self.use_const)
            description = _status_description(status, self.errors, by_status[status])
            existing = responses.get(status_key)
            if isinstance(existing, dict) and self.on_conflict != "replace":
                if "$ref" in existing:
                    plan.skipped_refs += 1
                    continue
                if self.on_conflict == "keep":
                    continue
                new, added = _merged_response(existing, status_key, schemas, description, self.known)
            else:
                schema = schemas[0] if len(schemas) == 1 else {"anyOf": schemas}
                new, added = {"description": description, "content": {MEDIA_TYPE: {"schema": schema}}}, schemas
            if new is None or new == existing:
                continue
            updated[status_key] = new
            documented.extend(by_status[status])
            self.written.update(name for name in map(_ref_name, added) if name is not None)
        if not documented:
            return None, documented
        return {status: updated[status] for status in sorted(updated, key=_response_order)}, documented


class _Plan:
    """Everything `document` will write, computed without touching the schema."""

    __slots__ = ("components", "documented", "operations", "responses", "skipped_refs")

    def __init__(self) -> None:
        self.components: dict[str, dict[str, Any]] = {}
        self.responses: list[tuple[dict[str, Any], dict[str, Any]]] = []
        self.operations = 0
        self.documented: set[int] = set()
        self.skipped_refs = 0


def _collect_targets(app: Any, error_map: ErrorMap, paths: Mapping[str, Any]) -> dict[tuple[str, str], Any]:
    """`(path, method)` → `(operation, sorted error indices)`, for operations that exist in `paths`.

    When several routes share a path and method, the last one wins, as in `get_openapi`, whose `paths` update
    overwrites earlier operations.
    """
    targets: dict[tuple[str, str], Any] = {}
    keys_by_call: dict[int, list[str]] = {}
    for path, method, route in iter_operations(app):
        path_item = paths.get(path)
        operation = path_item.get(method) if isinstance(path_item, dict) else None
        if not isinstance(operation, dict):
            continue
        indices: set[int] = set()
        for call in iter_callables(route):
            keys = keys_by_call.get(id(call))
            if keys is None:
                keys = keys_by_call[id(call)] = callable_keys(call)
            for key in keys:
                indices.update(error_map.indices(key))
        targets[(path, method)] = (operation, sorted(indices))
    return targets


def _plan(app: Any, error_map: ErrorMap, schema: dict[str, Any], matcher: Matcher | None, on_conflict: str) -> _Plan:
    plan = _Plan()
    paths = schema.get("paths")
    if not isinstance(paths, dict):
        return plan
    components = schema.get("components", {})
    existing_components = components.get("schemas", {}) if isinstance(components, dict) else None
    if not isinstance(components, dict) or not isinstance(existing_components, dict):
        raise ValueError("schema: `components` / `components.schemas` is not an object")
    use_const = not str(schema.get("openapi", "3.1")).startswith("3.0")
    errors = error_map.errors

    targets = _collect_targets(app, error_map, paths)
    if matcher is not None:
        for key, (operation, indices) in targets.items():
            targets[key] = (operation, [index for index in indices if not matcher(errors[index])])
    used = {index for _, indices in targets.values() for index in indices}
    names, added = _allocate_components(errors, used, existing_components, use_const=use_const)
    planner = _Planner(errors, names, _Schemas(ChainMap(added, existing_components)), on_conflict, use_const=use_const)

    for key in sorted(targets):
        operation, indices = targets[key]
        if not indices:
            continue
        responses = operation.get("responses", {})
        if not isinstance(responses, dict):
            raise ValueError(f"schema: responses of {key[1].upper()} {key[0]} is not an object")
        updated, documented = planner.operation(responses, indices, plan)
        if updated is not None:
            plan.responses.append((operation, updated))
            plan.operations += 1
            plan.documented.update(documented)
    plan.components = {name: body for name, body in added.items() if name in planner.written}
    return plan


def _apply(schema: dict[str, Any], plan: _Plan) -> int:
    """Write `plan` into `schema`; plain assignments only. Returns the number of response entries written."""
    written = 0
    for operation, responses in plan.responses:
        before = operation.get("responses", {})
        written += sum(1 for status, response in responses.items() if before.get(status) is not response)
        operation["responses"] = responses
    if plan.components:
        components = schema.setdefault("components", {})
        merged = {**components.get("schemas", {}), **plan.components}
        components["schemas"] = {name: merged[name] for name in sorted(merged)}
    return written


def document_schema(
    app: Any, error_map: ErrorMap, schema: dict[str, Any], matcher: Matcher | None, on_conflict: str
) -> Report:
    """Plan, then apply. An exception can only come from planning, so it leaves `schema` as it was."""
    plan = _plan(app, error_map, schema, matcher, on_conflict)
    written = _apply(schema, plan)
    used = {error_map.errors[index] for index in plan.documented}
    return Report(plan.operations, written, sorted(plan.components), len(used), plan.skipped_refs)


def document(
    app: Any,
    error_map: ErrorMap,
    *,
    schema: dict[str, Any] | None = None,
    ignore: Iterable[str] | str = (),
    on_conflict: OnConflict = "merge",
) -> Report:
    """Document the errors of every route of `app` in its OpenAPI schema, in place.

    Only operations already present in the schema are touched, so a route FastAPI leaves out of the document is
    never added to it. `schema` defaults to the app's own (built if needed, without errata's `setup` wrapper).
    For a status the operation already documents, `on_conflict` decides: `"merge"` folds both into one `anyOf`
    and keeps a hand-written description, `"keep"` leaves it, `"replace"` overwrites it. Merging compares schemas
    by meaning (annotations aside, `const` equal to a one-value `enum`) and looks into union components the
    existing schema refers to, so nothing already said is added again; a response that is a `$ref` is left alone
    unless replaced. Errors matching an `ignore` pattern (spec §4.8) are left out. Calling this again on the same
    schema changes nothing.

    Raises:
        ValueError: `on_conflict` is not one of the three values, the map is corrupt or the schema malformed.
        Exception: Whatever FastAPI raises while building the schema or enumerating routes. On any exception
            the schema is left unchanged.
    """
    if on_conflict not in ON_CONFLICT:
        raise ValueError(f"on_conflict must be one of {sorted(ON_CONFLICT)}, not {on_conflict!r}")
    if schema is None:
        from fastapi_errata._setup import original_openapi  # noqa: PLC0415 - imported on first use only

        schema = original_openapi(app)()
    if not isinstance(schema, dict):
        raise TypeError(f"schema: expected a dict, got {type(schema).__name__}")
    return document_schema(app, error_map, schema, compile_patterns(ignore), on_conflict)
