"""The error map (format v1) as light read-only containers, and the scan report that wraps it.

The JSON contract is `crates/errata-core/src/model.rs`. Loading is `json.load` plus one small object per *error*;
the `functions` table stays the plain dict the decoder built, because a production map has far more functions than
any one application ever looks up.
"""

import json
import os
from collections.abc import Mapping, Sequence
from typing import Any

#: The only map format this package understands.
FORMAT_VERSION = 1


class ErrorInfo:
    """One HTTP error: an error class, or an inline `HTTPException(status_code=…, detail=…)` (`name is None`).

    Attributes:
        status: HTTP status code.
        module: Module defining the error class; `None` for an inline error.
        name: `__qualname__` of the class inside `module`; `None` for an inline error.
        detail: Response detail; `None` when it is not a compile-time constant.
        detail_hint: The constant class-level message of an error whose `detail` is `None` because it appends a
            runtime reason to it; `None` otherwise. Shown as an example, never as the detail itself.
        code: Machine-readable code, when the project has one.
        bases: Project-defined ancestors, nearest first, as `"<module>:<qualname>"`.
    """

    __slots__ = ("bases", "code", "detail", "detail_hint", "module", "name", "status")

    status: int
    module: str | None
    name: str | None
    detail: str | None
    detail_hint: str | None
    code: str | None
    bases: tuple[str, ...]

    def __init__(
        self,
        status: int,
        *,
        module: str | None = None,
        name: str | None = None,
        detail: str | None = None,
        code: str | None = None,
        bases: Sequence[str] = (),
        detail_hint: str | None = None,
    ) -> None:
        self.status = status
        self.module = module
        self.name = name
        self.detail = detail
        self.detail_hint = detail_hint
        self.code = code
        self.bases = tuple(bases)

    @property
    def is_inline(self) -> bool:
        """Whether this is an inline `HTTPException(...)` rather than an error class."""
        return self.name is None

    @property
    def qualified_name(self) -> str | None:
        """`"<module>:<qualname>"` for an error class, `None` for an inline error."""
        if self.name is None:
            return None
        return f"{self.module}:{self.name}"

    def _key(self) -> tuple[int, str | None, str | None, str | None, str | None, str | None, tuple[str, ...]]:
        return (self.status, self.module, self.name, self.detail, self.detail_hint, self.code, self.bases)

    def __eq__(self, other: object) -> bool:
        if not isinstance(other, ErrorInfo):
            return NotImplemented
        return self._key() == other._key()

    def __hash__(self) -> int:
        return hash(self._key())

    def __repr__(self) -> str:
        what = self.qualified_name or "inline"
        return f"ErrorInfo({self.status}, {what}, detail={self.detail!r}, code={self.code!r})"


class ErrorMap:
    """Function → errors, as produced by the scanner.

    Attributes:
        version: Format version; always `FORMAT_VERSION` for a map that loaded.
        generator: `"errata <version>"` of the scanner that wrote it.
        errors: Every distinct error, indexed by the values of `functions`.
        functions: `"<module>:<qualname>"` → indices into `errors`. Indices are validated when looked up, not on
            load, so loading a large map costs one pass of the JSON decoder.
    """

    __slots__ = ("errors", "functions", "generator", "version")

    version: int
    generator: str
    errors: tuple[ErrorInfo, ...]
    functions: Mapping[str, Sequence[int]]

    def __init__(
        self,
        errors: Sequence[ErrorInfo] = (),
        functions: Mapping[str, Sequence[int]] | None = None,
        *,
        version: int = FORMAT_VERSION,
        generator: str = "errata",
    ) -> None:
        self.version = version
        self.generator = generator
        self.errors = tuple(errors)
        self.functions = functions if functions is not None else {}

    def indices(self, key: str) -> Sequence[int]:
        """Error indices of the function `key`, empty when the map does not list it.

        Raises:
            ValueError: The map lists `key` with an index that is not a valid position in `errors`.
        """
        found = self.functions.get(key)
        if not found:
            return ()
        count = len(self.errors)
        for index in found:
            if type(index) is not int or not 0 <= index < count:
                raise ValueError(f"error map: function {key!r} refers to error {index!r}, which does not exist")
        return found

    def lookup(self, key: str) -> list[ErrorInfo]:
        """The errors the function `key` (`"<module>:<qualname>"`) can raise.

        Raises:
            ValueError: The map entry for `key` is corrupt.
        """
        return [self.errors[index] for index in self.indices(key)]

    def __len__(self) -> int:
        return len(self.functions)

    def __repr__(self) -> str:
        return f"ErrorMap(version={self.version}, errors={len(self.errors)}, functions={len(self.functions)})"

    @classmethod
    def from_json(cls, data: Any) -> "ErrorMap":
        """Build a map from decoded JSON.

        Raises:
            ValueError: `data` is not a v1 error map.
        """
        if not isinstance(data, dict):
            raise ValueError("error map: expected a JSON object")
        version = data.get("version")
        if version != FORMAT_VERSION:
            raise ValueError(f"error map: format version {version!r} is not supported (expected {FORMAT_VERSION})")
        raw_errors = data.get("errors")
        functions = data.get("functions")
        if not isinstance(raw_errors, list) or not isinstance(functions, dict):
            raise ValueError("error map: `errors` must be a list and `functions` an object")
        generator = data.get("generator")
        return cls(
            [_error_from_json(item, position) for position, item in enumerate(raw_errors)],
            functions,
            version=FORMAT_VERSION,
            generator=generator if isinstance(generator, str) else "errata",
        )


def _error_from_json(item: Any, position: int) -> ErrorInfo:
    if not isinstance(item, dict):
        raise ValueError(f"error map: error {position} is not an object")
    status = item.get("status")
    if type(status) is not int or not 100 <= status <= 599:
        raise ValueError(f"error map: error {position} has an invalid status {status!r}")
    module, name, detail, hint, code = (
        item.get(field) for field in ("module", "name", "detail", "detail_hint", "code")
    )
    bases = item.get("bases") or []
    for field, value in (("module", module), ("name", name), ("detail", detail), ("detail_hint", hint), ("code", code)):
        if value is not None and not isinstance(value, str):
            raise ValueError(f"error map: error {position} has a non-string {field}")
    if (module is None) != (name is None):
        raise ValueError(f"error map: error {position} must have both or neither of `module` and `name`")
    if not isinstance(bases, list) or not all(isinstance(base, str) for base in bases):
        raise ValueError(f"error map: error {position} has invalid `bases`")
    return ErrorInfo(status, module=module, name=name, detail=detail, code=code, bases=bases, detail_hint=hint)


class ScanResult:
    """What a runtime scan produced.

    Attributes:
        map: The error map; possibly empty, never missing.
        diagnostics: Non-fatal problems, as the scanner reported them (`kind`, `path`, `line`, `message`).
        stats: Counters and timings (microseconds).
    """

    __slots__ = ("diagnostics", "map", "stats")

    map: ErrorMap
    diagnostics: tuple[Mapping[str, Any], ...]
    stats: Mapping[str, Any]

    def __init__(
        self,
        map: ErrorMap,
        diagnostics: Sequence[Mapping[str, Any]] = (),
        stats: Mapping[str, Any] | None = None,
    ) -> None:
        self.map = map
        self.diagnostics = tuple(diagnostics)
        self.stats = stats if stats is not None else {}

    def __repr__(self) -> str:
        return f"ScanResult({self.map!r}, diagnostics={len(self.diagnostics)})"

    @classmethod
    def failed(cls, kind: str, message: str) -> "ScanResult":
        """An empty result carrying one diagnostic: what a scan that produced no report amounts to."""
        return cls(ErrorMap(), [{"kind": kind, "path": None, "line": None, "message": message}])

    @classmethod
    def from_json(cls, text: str) -> "ScanResult":
        """Parse the scanner's report.

        Raises:
            ValueError: `text` is not a scan report carrying a v1 map.
        """
        data = _decode(text, "scan report")
        if not isinstance(data, dict):
            raise ValueError("scan report: expected a JSON object")
        diagnostics = data.get("diagnostics") or []
        stats = data.get("stats") or {}
        if not isinstance(diagnostics, list) or not isinstance(stats, dict):
            raise ValueError("scan report: malformed `diagnostics` or `stats`")
        return cls(ErrorMap.from_json(data.get("map")), [item for item in diagnostics if isinstance(item, dict)], stats)


#: Largest map file `load` reads. A real map is a few hundred kilobytes; anything far larger is not one.
MAX_MAP_BYTES = 64 * 1024 * 1024


def _decode(text: str | bytes, what: str) -> Any:
    """`json.loads`, with every way it can fail on hostile input turned into `ValueError`.

    `RecursionError` is included: the decoder recurses once per nesting level, so `[[[[…]]]]` exhausts the stack
    long before it exhausts memory, and must count as a corrupt file rather than escape as a crash.
    """
    try:
        return json.loads(text)
    except (UnicodeDecodeError, json.JSONDecodeError) as error:
        raise ValueError(f"{what} is not valid JSON: {error}") from None
    except RecursionError:
        raise ValueError(f"{what} is nested too deeply to be valid") from None


def load(path: str | os.PathLike[str], *, max_bytes: int = MAX_MAP_BYTES) -> ErrorMap:
    """Read a pre-generated error map (`errata generate`).

    The size is checked before anything is read, and the read itself is bounded too, because the size of a pipe or
    a file that is still growing is not known in advance.

    Raises:
        OSError: The file cannot be read.
        ValueError: The file is larger than `max_bytes`, not valid JSON, or not a v1 error map.
    """
    with open(path, "rb") as file:
        size = os.fstat(file.fileno()).st_size
        if size > max_bytes:
            raise ValueError(f"error map: {os.fspath(path)} is {size} bytes, more than the {max_bytes}-byte limit")
        raw = file.read(max_bytes + 1)
    if len(raw) > max_bytes:
        raise ValueError(f"error map: {os.fspath(path)} is more than the {max_bytes}-byte limit")
    return ErrorMap.from_json(_decode(raw, f"error map: {os.fspath(path)}"))
