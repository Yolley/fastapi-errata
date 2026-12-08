# errata: architecture and analysis specification

errata answers one question: **which HTTP errors can each API route return?** It answers it from the source code,
so nobody has to list error classes by hand in a route decorator, and it writes the answer into the OpenAPI document.

This document is the specification. Code and tests follow it; when they disagree, one of them is wrong.

## 1. Shape of the solution

```mermaid
flowchart LR
    subgraph rust["Rust: errata-core"]
        discover[discover *.py] --> extract[parse + extract facts<br/>parallel, one file at a time]
        extract --> link[link names,<br/>classes, calls]
        link --> propagate[propagate error sets<br/>over the call graph]
        propagate --> map[(error map<br/>function → errors)]
    end
    subgraph py["Python: errata"]
        map --> join[join with the live app:<br/>route → endpoint + dependency tree]
        join --> patch[patch app.openapi()]
    end
```

The split is deliberate:

- **What is static is analysed statically.** Which function raises what, and who calls whom, is in the source.
  The scanner turns that into a map from `"<module>:<qualname>"` to a set of errors.
- **What FastAPI decides at runtime is read at runtime.** Which routes exist, which are included in the schema,
  their final paths, and their full dependency tree (route-level, router-level and `include_router`-level) are only
  known to the live application. The Python layer walks each route's real `Dependant` tree, unions the error sets of
  the callables in it, and patches only operations that exist in the generated OpenAPI document.

Consequences: no guessing about `include_in_schema=settings.environment == …`, prefixes or enabled modules, and a
route that is not in the OpenAPI document is never documented, by construction.

### Two modes, one code path

| Mode | When the scan runs | Start-up cost | Use |
|---|---|---|---|
| **Pre-generated** | `errata generate` in the image build writes `errata.json` | read one small JSON file | production |
| **Runtime** | first `app.openapi()` call, in a child interpreter (or in-process, GIL released) | one scan (tens of milliseconds) | development, fallback |

Both modes produce the same map and feed the same join.

### Never-fail contract

Documentation must never block a build, a release or a launch.

- `errata_core::scan` returns a report, never a `Result`, and never panics: each file is analysed under
  `catch_unwind`, and so is the whole scan. A broken file contributes nothing; a broken scan yields an empty map.
- Parsing happens only on threads errata spawns, with an explicit stack size, after a size and nesting guard
  computed from the parser's own token stream, so hostile or generated input cannot overflow the stack.
- A wall-clock budget (`timeout-ms`) bounds the scan; every stage checks it. Hard limits bound files, graph nodes and
  memory (section 5).
- **Process isolation is the last line of defence.** A stack overflow or an out-of-memory kill cannot be caught
  in-process, so the two start-up paths run the scanner in a child process: the `errata` command supervises a worker
  and exits `0` even if the worker dies, and a runtime scan from `errata.setup` runs in a child interpreter that the
  parent kills when the budget is exceeded. A crash costs the documentation, never the build or the application.
  The child is given a minimal environment (loader paths, temp directory, locale) instead of the parent's. That is
  hygiene against a compromised dependency reading credentials from its environment, not a security boundary: the
  child runs as the same user. The boundary that holds is not running compiled code where the credentials are
  (`mode="prebuilt"`, and `errata generate` in a build stage without network or secrets).
- The CLI exits `0` whatever happens; `--strict` opts into status `2` for CI.
- The Python layer catches everything, logs one warning on the `fastapi_errata` logger and leaves the schema
  untouched.
- No `unsafe` code in `errata-core` and `errata-cli` (`forbid`); no `unwrap`/`expect`/`panic!` outside tests.

## 2. Repository layout

```
crates/errata-core     the analysis; a library with one entry point, scan()
crates/errata-cli      the `errata` command; a library (run()) plus a supervising binary
crates/errata-py       PyO3 extension `fastapi_errata._native`: scan() and cli(), nothing else
python/fastapi_errata  the FastAPI integration, pure Python, no runtime dependencies
tests/corpus           analysis cases: small Python trees with their expected maps
tests/python           tests of the Python layer
scripts                dependency-age audit, benchmarks
```

## 3. Output format (v1)

Defined in `crates/errata-core/src/model.rs`; that file is the contract.

```json
{
  "version": 1,
  "generator": "errata 0.1.0",
  "errors": [
    {"status": 404, "module": "app.errors", "name": "ListingNotFound", "detail": "Listing not found",
     "code": "LISTING_NOT_FOUND", "bases": ["app.lib.errors:NotFound", "app.lib.errors:DetailedHTTPException"]},
    {"status": 404, "module": null, "name": null, "detail": "Warehouse not found", "code": null, "bases": []}
  ],
  "functions": {
    "app.services.listing:get_listing": [0],
    "app.auth.dependencies:UserAuthDependency.__call__": [1]
  }
}
```

- `errors` is sorted by `(status, module, name, detail)`; `functions` by key. The file is reproducible.
- A function key is `module + ":" + __qualname__`, exactly what Python reports at runtime
  (`Class.method`, `outer.<locals>.inner`).
- Only functions with a non-empty set are listed.
- An error with `name: null` is an *inline* error: `raise HTTPException(status_code=404, detail="…")`.
  Two inline errors are the same error when status and detail are equal.
- `detail: null` means the detail is not a compile-time constant. When such an error still has a constant
  class-level message (an error that appends a runtime reason to it), that message is in `detail_hint`; the key is
  absent otherwise.

`ScanReport` (`{"map", "diagnostics", "stats"}`) wraps the map for callers that want to know how the scan went.

## 4. Analysis specification

### 4.1 Modules and files

- Scanned files: every `*.py` under the `include` paths (relative to `src`), minus `exclude`. Symlinks are not
  followed. An `exclude` entry containing `/` is a path prefix relative to `src`; one without is a file or directory
  name matched at any depth.
- Module name: the path relative to `src`, without `.py`, `/` → `.`; `pkg/__init__.py` is `pkg`.
- Files over `max-file-size`, or nested deeper than the guard allows, are skipped with a `skipped` diagnostic.
- A file with syntax errors is analysed as far as the parser recovered, with a `syntax` diagnostic. The exception
  is a syntax error inside an f-string or t-string replacement field: the parser's recovery there can re-read string
  contents as code, which the nesting guard cannot bound, so the whole file is skipped.

### 4.2 Definitions

- Every `def` / `async def` at any depth is a **function**, identified by module and `__qualname__`.
- Every `class` is a **class** with its base expressions, methods, nested classes, and class-level simple
  assignments (`NAME = expr`, `NAME: T = expr`, `NAME: T`).
- The same qualname defined more than once in a module (overloads, `if`/`else` definitions) is one function whose
  facts are the union of all definitions.
- Module-level code is not a function: it runs at import time, never while serving a request.

### 4.3 Name resolution

A dotted name is resolved from the scope it appears in:

1. function locals and parameters (innermost first), then enclosing functions;
2. module-level bindings: definitions, assignments, imports;
3. through imports: `import a.b`, `import a.b as c`, `from a import b`, `from a import b as c`, relative imports,
   and re-exports (a name imported into a package's `__init__` resolves to where it is defined). `from a import b`
   resolves `b` to the module `a.b` when `a` has no binding named `b`.

A name that leaves the scanned tree resolves to its **external dotted path** (`fastapi.HTTPException`,
`starlette.status.HTTP_404_NOT_FOUND`), which is what `base-classes`, `call-through` and status forms match against.
Star imports are followed for scanned modules. Resolution chains are bounded (cycle-safe).

### 4.4 Error classes

A class is an **error class** when one of its bases resolves, transitively through scanned classes, to one of
`base-classes`. Its **linearization** is the class followed by its bases, depth first, left to right, each class
once; every lookup below walks it in order.

The fields describe what the response carries, so they follow what the class hands to the base initializer:

1. **Initializer chain.** Take the first class in the linearization that defines `__init__`, and in it the call of a
   base initializer: `super().__init__(…)` or `<Base>.__init__(self, …)`. If that call passes the field
   (`status_code` / `detail` by keyword, or as first / second positional argument), the argument decides:

   | Argument | Field value |
   |---|---|
   | an accepted constant form (below) | that constant |
   | `self.X`, `cls.X`, `type(self).X`, `self.__class__.X` | class attribute `X` (any name), looked up along the linearization of the class being described; unbound or non-constant: unresolved / `null` |
   | a parameter of that `__init__` with a default | status: the default, by these rules; detail: `null` |
   | anything else (f-string, local variable, expression) | status: unresolved; detail: `null` |

   If the call does not pass the field, continue with the next class after it in the linearization that defines
   `__init__`. An `__init__` without a base-initializer call ends the chain.

   Only scanned classes take part; a class that is itself one of `base-classes` is the base initializer, not a link
   of the chain. `<Base>` may be any ancestor, and `super(C, self).__init__(…)` is the same call. Positional
   arguments are read as `(status_code, detail)` only when the call reaches the base initializer itself (no later
   class in the linearization defines `__init__`, or `<Base>` is one of `base-classes`); a call into another scanned
   `__init__` passes a field only by the keywords `status_code` / `detail`. A name imported inside `__init__` is a
   name like any other; a local variable assigned there is not a constant.
2. **Class attributes.** When no initializer passes the field: the first of `status-attrs` (respectively
   `detail-attrs`) that is bound anywhere along the linearization, attribute names tried in configured order.

`code` is the first of `code-attrs` bound along the linearization; otherwise it is derived from the class name
according to `code-style`.

`detail_hint`: when the detail is `null` and the first binding of one of `detail-attrs` along the linearization is
a constant, that constant is the hint. The common `detail=detail or self.DETAIL` is such a case: the response
carries the class message unless the raiser overrides it, so the schema is a string with that message as its
example.

Accepted **status** forms: an integer literal; any dotted name whose last segment is `HTTP_<3 digits>` or
`HTTP_<3 digits>_<WORDS>` (`status.HTTP_404_NOT_FOUND`); `HTTPStatus.<NAME>` for the standard names; a name that
resolves to a module- or class-level constant bound to one of these.

Accepted **detail** and **code** forms: a string literal (implicit concatenation and parentheses included); a name
that resolves to a module- or class-level constant bound to one (`ErrorCode.MISSION_NOT_FOUND`). Anything else,
f-strings included, is `null`.

A bare annotation (`NAME: T`) binds nothing. An error class whose status cannot be resolved is left out, with an
`unresolved-status` diagnostic.

`code-style = "screaming-snake"` must reproduce `humps.decamelize(name).upper()` (pyhumps 3.8) exactly:

```python
ACRONYM_RE = re.compile(r"([A-Z\d]+)(?=[A-Z\d]|$)")
SPLIT_RE = re.compile(r"([\-_]*[A-Z][^A-Z]*[\-_]*)")
def decamelize(s):
    if s.isupper() or s.isnumeric(): return s
    fixed = ACRONYM_RE.sub(lambda m: m.group(0).title(), s)
    return "_".join(part for part in SPLIT_RE.split(fixed) if part).lower()
```

`OAuthFailed` → `O_AUTH_FAILED`, `HTTPError` → `HTTP_ERROR`, `Sha256Mismatch` → `SHA256_MISMATCH`.

### 4.5 Raise sites

`raise X`, `raise X(...)`, with or without `from`, inside a function contributes to that function's **direct** set:

| Expression `X` | Contribution |
|---|---|
| resolves to an error class | that class |
| `A if cond else B`, `A or B` (possibly called, possibly parenthesised) | every branch, by these same rules |
| a call of one of `base-classes` itself | an inline error: status and detail from the `status_code` / `detail` keywords or the first two positional arguments, in the forms of 4.4; a non-constant status drops the site with an `unresolved-status` diagnostic; an omitted detail is the standard reason phrase of the status (`"Not Found"`, as in CPython 3.13's `http.HTTPStatus`) when the base class is FastAPI's or Starlette's, `null` otherwise, and `null` for an explicit `detail=None` or a status without a phrase |
| a local variable assigned from one of the above in the same function | what was assigned (flow-insensitive) |
| a parameter of the enclosing function | a **raising parameter**, see 4.6 |
| a call of a scanned function whose return annotation resolves to error classes | those classes |
| bare `raise`, or `raise e` where `e` is the name bound by the enclosing `except … as e` | nothing new: a re-raise (see 4.7) |
| anything else (`ValueError`, unresolved names) | nothing |

### 4.6 Calls

Each call expression inside a function body adds an edge from that function to what the callee resolves to.
Calls inside lambdas and comprehensions belong to the enclosing function. Decorator expressions and parameter
defaults run at definition time and are ignored. Unresolved callees are dropped and counted.

**Callee resolution**

| Callee | Resolves to |
|---|---|
| a scanned function | that function |
| a scanned class `C(...)` | `C.__init__`, found along C's bases |
| `module_alias.f(...)`, to any depth | by name resolution (4.3) |
| `C.m(...)` | method `m` found along C's bases, in the context of `C` |
| `self.m(...)`, `cls.m(...)` | method `m` found along the bases of the **context class** (below) |
| `super().m(...)` | `m` found along the bases after the defining class |
| `x.m(...)` where the type of `x` is known to be scanned class `C` | `m` in the context of `C`, **and** in the context of every scanned subclass of `C` |
| `x.m(...)` where the type of `x` is a scanned **protocol** `P` (a class listing `typing.Protocol` or `typing_extensions.Protocol`, possibly subscripted, among its bases) | `m` in the context of every scanned non-protocol class that defines or inherits every method `P` declares or inherits from its parent protocols (data members do not count) |
| `x(...)` where the type of `x` is scanned class `C` | `C.__call__`, like a method call |
| `with x:` / `async with x:` where the type of `x` is scanned class `C` | `C.__enter__` and `C.__exit__` / `C.__aenter__` and `C.__aexit__`, like method calls |
| a nested function | that function; a function is also assumed to call every function defined directly inside it |

**Types of expressions**, used only to resolve receivers, come from:

- parameter annotations, annotated assignments, and class-level annotations;
- `x = C(...)`, `with C(...) as x`, module-level `x = C(...)` (also when `x` is imported elsewhere);
- `self.attr = …` assignments in `__init__` and class-level `attr: T`, for `obj.attr.m()`;
- the return annotation of a scanned function or method, including `@property` and `@cached_property`, for
  `f().m()`, `x = f()` and `obj.prop.m()`;
- `await x` has the type of `x`.

Annotations are read through `Optional[T]`, `T | None`, `Annotated[T, …]`, string annotations and generic
subscripts (`C[T]` is `C`); a union of scanned classes yields each member. A name in an annotation that resolves
(through imports) to a module-level **type alias** (`Alias = <annotation>`, `Alias: TypeAlias = <annotation>`,
`type Alias = <annotation>`) stands for the aliased annotation, so `service: ServiceDependency` with
`ServiceDependency = Annotated[Service, Depends(provide_service)]` types `service` as `Service`.

**Context classes.** A method is analysed once per class that exposes it. `Base.run` calling `self.step()` resolves
`step` along `Sub`'s bases when analysed as `Sub.run`. That is why the map lists `Sub.run` separately, and why
`type(obj).__qualname__` is the right lookup key for an instance.

**Raising parameters.** When a function raises one of its own parameters (`raise not_found_error()`,
`raise error`), the error belongs to the call site: for each call of that function, the argument bound to that
parameter (by keyword or position) is added to the *caller's* direct set when it is an error class, a call of an
error class (`fail_with(NotFound())`), or an inline call of a base class; when the argument is omitted, the
parameter's default is used the same way. The contribution is a site on the line of the call: guards and pragmas
there apply to it. A pragma on the `raise` line inside the function, or on its `def` line, filters what the
parameter can contribute to any caller, and so do the `try` statements and swallowing decorators around that
`raise`.

**Call-through.** A call whose callee resolves to one of `call-through` adds an edge to its first positional
argument when that argument resolves to a scanned function. Other function references passed as arguments
(`background_tasks.add_task(f, …)`) are *not* calls: their errors cannot reach the response.

### 4.7 `try` / `except` masking

A raise site or call site inside the **body** of a `try` (not its handlers, `else` or `finally`) is *guarded* by
that statement's handlers, and by those of every enclosing `try` in the same function.

A handler **swallows** when its body contains neither a bare `raise` nor a `raise` of its own bound name (nested
function bodies excluded); otherwise it **re-raises**. `except*` is treated like `except`.

Handlers are tried **in order**, as Python does: for each error, the first handler whose caught types include it
decides. A swallowing handler masks the error for the sites the statement guards; a re-raising handler lets it
through, whatever later handlers catch. What a handler catches:

| Handler catches | Errors it includes |
|---|---|
| a scanned error class | that class and its subclasses |
| one of `base-classes` | every error |
| `Exception`, `BaseException`, bare `except:` | every error |
| a tuple | what any member includes |
| anything else | none |

`with contextlib.suppress(A, B):` guards its body like a `try` with one swallowing handler for `(A, B)`. An error
raised inside a handler body is an ordinary raise site, guarded only by the enclosing `try` statements.

**Swallowing decorators.** A function decorated with one of `swallowing-decorators` is guarded as a whole, like the
body of a `try` with one swallowing handler: nothing that handler includes leaves the function. The handler catches
what the decorator's first positional or `exception=` argument names, and `Exception` when the decorator is used
bare or without that argument; an argument that names anything else catches nothing.

### 4.8 Ignoring errors

**Patterns** share one grammar across the configuration (`ignore`), pragmas and the Python API. The Rust and Python
implementations must agree on every input.

A pattern is trimmed. A trailing `+` (optionally preceded by spaces) is the *subclass flag*. What remains is one of:

| Pattern | Matches |
|---|---|
| three digits from `100` to `599` | errors with exactly this status |
| a digit `1`–`5` followed by `xx` (`4xx`, `5XX`) | errors whose status is in that class |
| one Python identifier (`ListingNotFound`, `LISTING_NOT_FOUND`) | the error classes whose name (last segment of the qualname) equals it, and the errors whose code equals it |
| two or more identifiers joined by `.` or `:` (`app.errors.ListingNotFound`, `app.errors:ListingNotFound`) | the error class whose `module.qualname` equals the pattern with every `:` read as `.` |

With the subclass flag, an identifier pattern matches classes only (not codes) and also matches every subclass of
the classes it matches; the flag is invalid on a status pattern. Inline errors have no class and no code: only
status patterns match them. Anything else (`600`, `40`, `6xx`, an empty pattern, a segment that is not a Python
identifier) is unparseable: it is reported (`pattern` diagnostic) and matches nothing. Identifiers follow Python's
rules (Unicode `XID`), and an empty pragma list (`ignore[]`) ignores nothing.

**Pragmas** are comments, matched on the physical line where the statement or expression starts:

- `# errata: ignore` drops every raise site and call site that starts on that line.
- `# errata: ignore[Pattern, Pattern]` drops only matching errors from those sites.
- On a `def` / `async def` line, the same two forms apply to the function as a whole: the errors do not leave it.

**Configuration** `ignore` applies to every function.

### 4.9 Propagation

For every function `f`:

```
errors(f) = pragma_f( direct(f) ∪ ⋃ over edges f→g of mask_edge( errors(g) ) ) − config ignore
```

the least fixed point over the call graph. Recursion and mutual recursion are ordinary cycles.

## 5. Implementation requirements

These are requirements, not suggestions; reviews check them.

**Speed**

- Parse and extract in parallel, one file per task, with scoped `std::thread`s pulling from an atomic index. No
  global thread pool: nothing may outlive the scan inside a host process.
- The AST of a file is dropped before the next file is parsed. Only compact *facts* survive: interned names,
  definitions, raise sites, call sites, guards. Source text is not retained.
- Linking and propagation work on dense integer ids and bit sets: strongly connected components in reverse
  topological order, one `u64` word block per component.
- Comment scanning for pragmas is skipped for files that do not contain the bytes `errata:`.

**Memory**

- Peak memory is bounded by `threads × largest AST` plus the facts. Buffers are reused per worker.
- `max-file-size` bounds a single allocation; diagnostics are capped (`MAX_DIAGNOSTICS`).

**Robustness**

- Worker threads get an explicit stack size; the caller's thread never parses.
- The nesting guard is computed from the parser's own lexer, never from a second, hand-written reading of the
  source: two lexers that disagree on one byte are a stack overflow. A file the guard cannot fully account for is
  rejected, not parsed.
- The deadline is checked between files and inside every loop whose length depends on the input: directory walk,
  graph construction, propagation, explanation.
- Hard limits, each reported with a `limit` diagnostic and an empty map: `max-files`, and caps on graph nodes
  (500 000), call edges (5 000 000), the bytes of the propagation rows (64 MiB) and the function-error pairs of the
  map (4 000 000). They exist for pathological inputs: a real service is two to three orders of magnitude below
  each. Thread count is clamped to the number of files and to 64.
- The nesting guard relies on lexer entry points the parser crate does not document; they are pinned with the crate
  version, and the adversarial tests are what must pass before that version moves.
- Name resolution is memoised and cycle-cut per scope and name; no input may make it superlinear in the number of
  bindings.
- Output is deterministic regardless of thread count and file system order.
- Nothing is printed with a macro that panics when the stream is closed; the map is written before any summary.

## 6. Python layer

```python
import fastapi_errata as errata

errata.setup(app)                              # pre-generated map if present, else a runtime scan
errata.setup(app, prebuilt="app/errata.json")  # explicit map location
errata.setup(app, mode="runtime", ignore=["5xx"])
```

`setup` wraps `app.openapi`: the first call builds the schema as usual, then documents it. Nothing happens at import
time, and nothing is raised: every failure is one warning on the `fastapi_errata` logger and an
untouched schema.

- **Map source.** `mode="auto"` (default) loads the pre-generated file when it exists and falls back to a runtime
  scan; `"prebuilt"` and `"runtime"` force one; `"off"` and the environment variable `ERRATA_DISABLE=1` make
  `setup` a no-op. The file is looked up at `prebuilt`, else `$ERRATA_MAP`, else the `output` configured in
  `errata.toml` / `[tool.errata]` under `root`, else `<root>/errata.json`. Files larger than a size cap are refused.
- **Isolation.** A runtime scan started by `setup` runs in a child interpreter (`isolate=True`, the default): the
  parent waits at most the scan budget, then kills the child. A crash, a hang and the scanner's transient memory all
  stay outside the application process. `isolate=False` scans in-process, which is faster by one interpreter
  start-up. When no child can be started, the scan falls back to in-process.
- **Join.** Routes are enumerated the way FastAPI enumerates them for OpenAPI, so nested and lazily included
  routers are covered. For each route, the endpoint and every callable in its dependency tree is turned into a key:
  functions by `__module__`/`__qualname__`, callable instances by their class and `__call__`, bound methods by the
  class of the object they are bound to, classes by `__init__`; `functools.partial` and `__wrapped__` are unwrapped.
- **Patch.** Only operations present in the generated document are touched. For each status code the operation
  gets a response whose schema is the error body: `{"detail": const, "code": const}` when the error has a code,
  `{"detail": const}` otherwise, `{"detail": string}` when the detail is dynamic (with the `detail_hint` as an
  example when there is one). Class errors become `components.schemas` entries named after the class and are
  referenced; several errors under one status become `anyOf`. A name already taken by a different schema gets a
  numeric suffix (`NotFound2`); module paths never appear in the document.
- **Hand-written responses** (`responses=…`) are kept and merged, never duplicated or overwritten: a schema that
  is already there, directly or as a member of a referenced union component (`AOrB`), is not added again; a
  response given as a `$ref` is left alone. Schemas are compared by meaning, so a `const` and a one-value `enum`
  are the same; errata writes whichever the document's OpenAPI version uses.
- **Concurrency.** A schema is documented once, under a lock; callers that arrive while it is being documented
  wait for the finished document instead of receiving a half-patched one.
- **An empty map is suspicious.** When a scan finds no function at all, one warning names the scanned root.

## 7. Configuration

`[tool.errata]` in `pyproject.toml`, or `errata.toml`. All keys are optional.

| Key | Default | Meaning |
|---|---|---|
| `src` | `"."` | directory holding the top-level packages |
| `include` | `["."]` | what to scan, relative to `src` |
| `exclude` | caches, virtualenvs, `migrations`, `tests` | what to skip; setting it **replaces** the defaults |
| `base-classes` | FastAPI / Starlette `HTTPException` | exception types whose subclasses are HTTP errors |
| `status-attrs` | `["STATUS_CODE", "status_code"]` | class attributes holding the status |
| `detail-attrs` | `["DETAIL", "detail"]` | class attributes holding the detail |
| `code-attrs` | `["CODE", "code"]` | class attributes holding an explicit code |
| `code-style` | `"none"` | `"screaming-snake"` derives the code from the class name |
| `ignore` | `[]` | error patterns to leave out everywhere |
| `call-through` | thread-pool helpers | callables that invoke their first argument |
| `swallowing-decorators` | `[]` | decorators that catch and swallow exceptions around the function (4.7) |
| `output` | `"errata.json"` | where `errata generate` writes the map |
| `threads` | `0` | worker threads; `0` is `min(cores, 8)` |
| `max-file-size` | `1048576` | larger files are skipped |
| `max-files` | `100000` | a scan that discovers more `*.py` files (after `exclude`) stops with a `limit` diagnostic; `0` disables the cap |
| `timeout-ms` | `10000` | scan budget; `0` disables it |

## 8. Known limits

Static analysis of Python is an approximation. The choices above err towards documenting an error that a route
could plausibly return. What is not seen:

- dynamic dispatch through untyped values (`getattr`, dictionaries of callables, untyped attributes);
- errors raised by code outside the scanned tree (third-party security schemes, middleware);
- errors produced by exception *handlers* that translate non-HTTP exceptions;
- property bodies reached by attribute access rather than a call;
- a raising parameter forwarded through another function's parameter;
- an endpoint wrapped by a decorator that does not use `functools.wraps`: its runtime name is the wrapper's.

For those, a hand-written `responses=` on the route still works and is merged with what errata finds.

What is over-reported:

- **value-dependent raises.** The analysis does not look at argument values, so `if not allow_none: raise NotFound`
  reaches callers that never pass `allow_none=False`. `# errata: ignore[NotFound]` on the call line removes it.
- a `return` inside `finally` swallows at runtime but is not modelled;
- method lookup is depth first, left to right, which differs from Python's C3 order only in diamond hierarchies.
