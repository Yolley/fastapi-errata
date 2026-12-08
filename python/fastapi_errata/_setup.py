"""`setup`: wrap `app.openapi` so that every new schema object is documented once, and nothing ever raises."""

import logging
import os
import threading
from collections.abc import Callable, Iterable
from pathlib import Path
from typing import Any, Literal

from fastapi_errata._config import DEFAULT_OUTPUT, configured_output, read_config
from fastapi_errata._model import ErrorMap, ScanResult, load
from fastapi_errata._patch import ON_CONFLICT, OnConflict, document_schema
from fastapi_errata._patterns import Matcher, compile_patterns
from fastapi_errata._scan import overrides_json, scan

logger = logging.getLogger("fastapi_errata")

Mode = Literal["auto", "prebuilt", "runtime", "off"]
MODES: frozenset[str] = frozenset({"auto", "prebuilt", "runtime", "off"})
DEFAULT_MAP = DEFAULT_OUTPUT
#: Diagnostic kinds that mean the scan as a whole went wrong (spec §3); every other kind concerns one file or site.
FAILURE_KINDS = ("panic", "timeout", "limit", "io", "config")
#: Exceptions that are a request to stop, not a failure of errata: they are never swallowed.
_PASS_THROUGH = (KeyboardInterrupt, SystemExit, GeneratorExit)
_FALSY = frozenset({"", "0", "false", "no", "off"})
#: Attribute of the wrapper function that holds its state; also how a second `setup` finds the first one.
_STATE_ATTRIBUTE = "_errata_state"


class _MapUnavailable(Exception):
    """Neither a pre-generated map nor a runtime scan could provide one."""


def _failure_summary(diagnostics: Iterable[Any]) -> str | None:
    """`"io: 2, timeout: 1; first: <message>"` for the failure diagnostics, `None` when there are none."""
    counts: dict[str, int] = {}
    first: str | None = None
    for diagnostic in diagnostics:
        kind = diagnostic.get("kind")
        if kind not in FAILURE_KINDS:
            continue
        counts[kind] = counts.get(kind, 0) + 1
        if first is None:
            first = str(diagnostic.get("message", ""))
            path = diagnostic.get("path")
            if path:
                first = f"{path}: {first}"
    if not counts:
        return None
    kinds = ", ".join(f"{kind}: {count}" for kind, count in sorted(counts.items()))
    return f"{kinds}; first: {first}"


def _is_filesystem_root(path: Path) -> bool:
    resolved = path.resolve()
    return resolved == Path(resolved.anchor)


class _State:
    """What the wrapper keeps between calls: the options to obtain a map again, and which schema it documented.

    The map itself is not kept: it is loaded when a new schema object appears and dropped once that schema is
    documented, so a long-running process holds no more than the (already cached) schema.

    `inflight` and `done` are separate on purpose. Only `done` (documented, or failed for good) allows the lock-free
    fast path; a caller that finds the schema in flight waits on the lock and so receives the finished document,
    never a half-patched one.
    """

    __slots__ = (
        "config_file",
        "done",
        "inflight",
        "isolate",
        "lock",
        "matcher",
        "mode",
        "on_conflict",
        "original",
        "overrides",
        "prebuilt",
        "root",
        "warned",
    )

    def __init__(
        self,
        original: Callable[[], Any],
        *,
        mode: str,
        prebuilt: str | os.PathLike[str] | None,
        root: str | os.PathLike[str] | None,
        config_file: str | os.PathLike[str] | None,
        matcher: Matcher | None,
        on_conflict: str,
        isolate: bool,
        overrides: dict[str, Any],
    ) -> None:
        self.original = original
        self.mode = mode
        self.prebuilt = prebuilt
        self.root = root
        self.config_file = config_file
        self.matcher = matcher
        self.on_conflict = on_conflict
        self.isolate = isolate
        self.overrides = overrides
        # Re-entrant: should documenting ever call back into `app.openapi()` on the same thread, that call gets the
        # in-flight schema instead of a deadlock.
        self.lock = threading.RLock()
        self.inflight: Any = None
        self.done: Any = None
        self.warned: set[str] = set()

    def warn(self, message: str) -> None:
        """Log `message` once per `setup`, so a recurring cause cannot flood the log on every schema rebuild."""
        if message not in self.warned:
            self.warned.add(message)
            logger.warning("errata: %s", message)

    def map_path(self) -> Path:
        """The pre-generated map.

        `prebuilt`, else `$ERRATA_MAP`, else `<root>/<output>` where `output` comes from the `output` override, else
        the configuration file (`config_file`, else `errata.toml` / `[tool.errata]` under `root`), else
        `errata.json`.
        """
        if self.prebuilt is not None:
            return Path(self.prebuilt)
        from_env = os.environ.get("ERRATA_MAP")
        if from_env:
            return Path(from_env)
        root = Path(self.root if self.root is not None else ".")
        output = self.overrides.get("output")
        if not output:
            output = configured_output(read_config(root, self.config_file)) or DEFAULT_MAP
        return root / output

    def obtain_map(self) -> ErrorMap:
        """Load or scan, according to the mode.

        Raises:
            _MapUnavailable: Nothing could provide a map; the message says why.
        """
        reasons: list[str] = []
        if self.mode in ("auto", "prebuilt"):
            path = self.map_path()
            try:
                error_map = load(path)
            except FileNotFoundError:
                reasons.append(f"no pre-generated map at {path}")
            except (OSError, ValueError) as error:
                reasons.append(f"cannot use the pre-generated map {path}: {error}")
            else:
                if not error_map.functions:
                    self.warn(f"the error map {path} lists no function; nothing will be documented")
                return error_map
            if self.mode == "prebuilt":
                raise _MapUnavailable(reasons[0])
            logger.debug("errata: %s; falling back to a runtime scan", reasons[0])
        if self.root is None and _is_filesystem_root(Path.cwd()):
            # A service started from `/` without `root=` would scan the whole file system.
            reasons.append("not scanning the filesystem root (the current directory); pass `root=` to setup")
            raise _MapUnavailable("; ".join(reasons))
        root = self.root if self.root is not None else "."
        try:
            result = scan(root, config_file=self.config_file, isolate=self.isolate, **self.overrides)
        except ImportError as error:
            reasons.append(f"the native extension is not available for a runtime scan ({error})")
            raise _MapUnavailable("; ".join(reasons)) from None
        except (TypeError, ValueError) as error:
            reasons.append(f"runtime scan failed: {error}")
            raise _MapUnavailable("; ".join(reasons)) from None
        if reasons and not reasons[0].startswith("no pre-generated map"):
            # A broken file in the image is worth knowing about even when the scan made up for it.
            self.warn(reasons[0] + "; used a runtime scan instead")
        self.report_scan(result, root)
        return result.map

    def report_scan(self, result: ScanResult, root: str | os.PathLike[str]) -> None:
        """One warning for failure diagnostics, or for an empty map; every other diagnostic at debug level."""
        where = os.path.abspath(root)
        summary = _failure_summary(result.diagnostics)
        if summary is not None:
            self.warn(f"the runtime scan of {where} failed, error responses may be missing: {summary}")
        elif not result.map.functions:
            files = result.stats.get("files")
            scanned = f" in {files} files" if isinstance(files, int) else ""
            self.warn(
                f"the runtime scan of {where} found no function that raises an HTTP error{scanned}; "
                "check `root` and `include`"
            )
        for diagnostic in result.diagnostics:
            if diagnostic.get("kind") not in FAILURE_KINDS:
                logger.debug("errata: scan diagnostic: %s", diagnostic)


def _disabled_by_environment() -> bool:
    return os.environ.get("ERRATA_DISABLE", "").strip().lower() not in _FALSY


def original_openapi(app: Any) -> Callable[[], Any]:
    """`app.openapi` as it was before `setup` wrapped it (or as it is, when it was not wrapped)."""
    current = app.openapi
    state = getattr(current, _STATE_ATTRIBUTE, None)
    return state.original if isinstance(state, _State) else current


def _document_once(app: Any, state: _State, schema: Any) -> None:
    """Document `schema` unless it is the object documented (or attempted) last. Failures are warnings.

    Returns only once `schema` is finished: a caller that arrives while another thread documents it waits on the
    lock. Every exception is a warning except `KeyboardInterrupt`, `SystemExit` and `GeneratorExit`; that includes
    `BaseException`s such as PyO3's `PanicException`, which must not escape `app.openapi()` either.
    """
    if schema is state.done or not isinstance(schema, dict):
        return
    with state.lock:
        if schema is state.done or schema is state.inflight:
            return  # finished meanwhile, or a re-entrant call from the documenting thread itself
        state.inflight = schema
        try:
            report = document_schema(app, state.obtain_map(), schema, state.matcher, state.on_conflict)
        except _PASS_THROUGH:
            raise  # not marked done: the next request tries again
        except _MapUnavailable as error:
            state.warn(f"error responses not documented: {error}")
        except BaseException as error:  # the never-fail contract (spec §1)
            state.warn(f"error responses not documented: {type(error).__name__}: {error}")
        else:
            logger.debug("errata: documented %r", report)
        finally:
            state.inflight = None
        # Recorded after a failure too: a schema that failed once is not retried on every request for it.
        state.done = schema


def _install(
    app: Any,
    *,
    prebuilt: str | os.PathLike[str] | None,
    mode: str,
    root: str | os.PathLike[str] | None,
    config_file: str | os.PathLike[str] | None,
    ignore: Iterable[str] | str,
    on_conflict: str,
    isolate: bool,
    overrides: dict[str, Any],
) -> None:
    if mode not in MODES:
        raise ValueError(f"mode must be one of {sorted(MODES)}, not {mode!r}")
    if on_conflict not in ON_CONFLICT:
        raise ValueError(f"on_conflict must be one of {sorted(ON_CONFLICT)}, not {on_conflict!r}")
    if mode == "off" or _disabled_by_environment():
        logger.debug("errata: disabled")
        return
    overrides_json(overrides)  # validates the keys now, rather than at the first schema request
    current = app.openapi
    previous = getattr(current, _STATE_ATTRIBUTE, None)
    state = _State(
        previous.original if isinstance(previous, _State) else current,
        mode=mode,
        prebuilt=prebuilt,
        root=root,
        config_file=config_file,
        matcher=compile_patterns(ignore),
        on_conflict=on_conflict,
        isolate=bool(isolate),
        overrides=dict(overrides),
    )
    if isinstance(previous, _State):
        state.done = previous.done

    def openapi() -> Any:
        schema = state.original()
        _document_once(app, state, schema)
        return schema

    setattr(openapi, _STATE_ATTRIBUTE, state)
    openapi.__doc__ = getattr(state.original, "__doc__", None)
    app.openapi = openapi


def setup(
    app: Any,
    *,
    prebuilt: str | os.PathLike[str] | None = None,
    mode: Mode = "auto",
    root: str | os.PathLike[str] | None = None,
    config_file: str | os.PathLike[str] | None = None,
    ignore: Iterable[str] | str = (),
    on_conflict: OnConflict = "merge",
    isolate: bool = True,
    **overrides: Any,
) -> None:
    """Document the HTTP errors of every route of `app` in its OpenAPI schema.

    Only wraps `app.openapi`; the map is read (or scanned) when a schema object is first returned, and that
    schema is documented in place, once. Never raises: a problem is one warning on the `fastapi_errata` logger and the
    schema stays as FastAPI built it.

    Args:
        app: The FastAPI application (duck-typed: anything with `openapi()` and `routes`).
        prebuilt: Path of the pre-generated map; else `$ERRATA_MAP`, else the configured `output` under `root`,
            else `<root>/errata.json`. Files over 64 MiB are refused.
        mode: `"auto"` uses the pre-generated map when it loads and scans otherwise; `"prebuilt"` and
            `"runtime"` force one source; `"off"` does nothing, as does a truthy `$ERRATA_DISABLE`.
        root: Project root for the runtime scan and the default map location; the current directory if `None`,
            except that the filesystem root is never scanned by default.
        config_file: Scanner configuration file for the runtime scan.
        ignore: Error patterns (spec §4.8) to leave undocumented.
        on_conflict: What to do with a status the operation already documents: `"merge"`, `"keep"`, `"replace"`.
        isolate: Run a runtime scan in a child interpreter, killed when it exceeds the scan budget, so that a
            crash or a hang in the scanner cannot take the application down. `False` scans in-process.
        **overrides: Scanner configuration in snake_case (`include=["app"]`, `code_style="screaming-snake"`).
    """
    try:
        _install(
            app,
            prebuilt=prebuilt,
            mode=mode,
            root=root,
            config_file=config_file,
            ignore=ignore,
            on_conflict=on_conflict,
            isolate=isolate,
            overrides=overrides,
        )
    except _PASS_THROUGH:
        raise
    except BaseException as error:  # the never-fail contract (spec §1)
        logger.warning("errata: setup failed, error responses will not be documented: %s", error)
