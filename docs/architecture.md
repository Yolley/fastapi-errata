# errata: design and analysis rules

This is the specification. Code and tests follow it; when they disagree, one of them is wrong.

## 1. Design

errata answers one question per route: which HTTP errors can it raise? The work is split in two, because each half
needs information the other does not have.

```mermaid
flowchart LR
    src["Python sources"] --> scan["Rust scanner<br/>parse, resolve, propagate"]
    scan --> map[("error map<br/>function → errors")]
    app["live FastAPI app<br/>routes, dependency trees"] --> join["Python layer<br/>join map with routes"]
    map --> join
    join --> doc["OpenAPI document<br/>with error responses"]
```

| Part | Knows | Produces |
|---|---|---|
| Static (Rust) | who raises what, who calls whom | `"<module>:<qualname>"` → errors |
| Runtime (Python) | which routes exist and their dependency trees; only the live app knows this | the patched `app.openapi()` |

The join starts from the generated OpenAPI document, so a route that is not in it is never documented.

| Mode | When the scan runs | Use |
|---|---|---|
| Pre-generated | `errata generate` at build time writes `errata.json` | production |
| Runtime | first `app.openapi()` call, in a child interpreter | development, fallback |

### Never-fail contract

Documentation never blocks a build or a launch.

- **No errors, no panics.** `scan` returns a report, never an error. Every file, and the whole scan, runs under
  `catch_unwind`. No `unsafe` in the analysis; no `unwrap`/`expect`/`panic!` outside tests.
- **Guarded parsing.** Parsing runs only on errata's own threads, after a size and nesting guard built on the
  parser's own lexer.
- **Bounded.** `timeout-ms` and the hard limits (section 5) bound every stage.
- **Process isolation.** The CLI and runtime scans run the scanner in a supervised child process, so a crash or hang
  costs only the documentation. The child gets a minimal environment; that is hygiene, not a sandbox.
- **Exit status.** The CLI exits `0` (`2` with `--strict`). The Python layer logs one warning and leaves the schema
  untouched.

## 2. Layout

```
crates/errata           the analysis (scan()) and the errata command
  src/scan              files to facts: discovery, guard, extraction
  src/resolve           names, types, classes
  src/graph             call graph, propagation, explanations
  tests/corpus          analysis cases with expected maps
crates/errata-python    the extension fastapi_errata._native
python/fastapi_errata   the FastAPI integration, stdlib only
tests                   tests of the Python layer
```

## 3. Output (v1)

The contract is `crates/errata/src/model.rs`.

```json
{
  "version": 1,
  "generator": "errata 0.1.0",
  "errors": [
    {"status": 404, "module": "app.errors", "name": "OrderNotFound", "detail": "Order not found",
     "code": "ORDER_NOT_FOUND", "bases": ["app.errors:NotFound"]},
    {"status": 404, "module": null, "name": null, "detail": "Warehouse not found", "code": null, "bases": []}
  ],
  "functions": {"app.orders.service:get_order": [0], "app.auth:UserAuth.__call__": [1]}
}
```

`functions` maps each function to indexes into `errors`.

| Field | Meaning |
|---|---|
| `module`, `name` | the error class; both `null` for an inline `raise HTTPException(...)` |
| `detail` | the constant detail; `null` when it is not constant |
| `detail_hint` | only present when `detail` is `null`: the class-level message the detail starts from |
| `code` | explicit or derived code (4.4), else `null` |
| `bases` | scanned ancestors, nearest first; empty for an inline error |

- **Deterministic.** `errors` sorted by `(status, module, name, detail)`, `functions` by key.
- **Keys** are `module:__qualname__` as Python reports it. Only non-empty sets are listed.
- **Inline errors** are equal when status and detail are.

## 4. Analysis rules

Each subsection is one step. A small example runs through them:

```python
from fastapi import HTTPException

class NotFound(HTTPException):          # 4.4: an error class, status 404
    def __init__(self):
        super().__init__(404, "Not found")

def load(key):                          # 4.5: raises NotFound directly
    raise NotFound()

def get_order(key):                     # 4.6: calls load, so inherits NotFound
    try:
        return load(key)
    except KeyError:                    # 4.7: does not include NotFound, masks nothing
        return None
```

Result (4.9): `errors(load) = errors(get_order) = {NotFound}`.

### 4.1 Files

- Scanned: every `*.py` under `include` (relative to `src`), minus `exclude`. Symlinks are not followed.
- An `exclude` entry with a `/` is a path prefix; one without is a name at any depth.
- Module name: path relative to `src`, dots for slashes; `pkg/__init__.py` is `pkg`.
- Skipped with a diagnostic: files over `max-file-size`, files the nesting guard rejects, and files with a syntax
  error inside an f-string or t-string field.
- Any other syntax error: whatever the parser recovered is analysed.

### 4.2 Definitions

- Every `def`, at any depth, is a function keyed by module and `__qualname__`.
- A qualname defined several times in a module is one function: the union of its definitions.
- Module-level code is not a function.
- A class has bases, methods, nested classes and class-level assignments (`NAME = v`, `NAME: T = v`). A bare
  `NAME: T` binds nothing.

### 4.3 Names

- **Lookup order:** locals and parameters, enclosing functions, module bindings, then imports.
- **Imports:** all forms, relative imports, re-exports, and star imports of scanned modules. `from a import b` is
  the module `a.b` when `a` binds no `b`.
- **Outside the tree:** a name that leaves the scanned tree resolves to its external dotted path
  (`fastapi.HTTPException`).
- Chains are bounded.

### 4.4 Error classes

An **error class** has a base that resolves, through scanned classes, to one of `base-classes`.

Its **linearization** is the class, then its bases depth first, left to right, each once.

#### Status and detail

Each is what the class passes to the base initializer. Step 1 is tried first; step 2 only when it finds nothing.

**Step 1: initializer chain.** Start at the first class in the linearization that defines `__init__`, and find
its base-initializer call: `super().__init__(…)`, `super(C, self).__init__(…)` or `<Ancestor>.__init__(self, …)`.

- The call passes the field (`status_code` / `detail`): the argument decides, per the table below.
- The call does not pass it: continue with the next class that defines `__init__`.
- There is no base-initializer call: the chain ends.

| Argument | Value |
|---|---|
| a constant (forms below) | that constant |
| `self.X`, `cls.X`, `type(self).X`, `self.__class__.X` | class attribute `X` (any name) along the linearization; unbound: unresolved / `null` |
| a parameter of that `__init__` with a default | status: the default; detail: `null` |
| anything else (f-string, local variable, expression) | status: unresolved; detail: `null` |

Only scanned classes are links; a class in `base-classes` is the base initializer. Positional arguments count as
`(status_code, detail)` only in a call that reaches the base initializer; a call into another scanned `__init__`
passes fields by keyword only.

**Step 2: class attributes.** The first of `status-attrs` / `detail-attrs` bound along the linearization, names
tried in configured order.

```python
class AppError(HTTPException):
    STATUS = 500
    def __init__(self, detail: str = "error"):
        super().__init__(status_code=self.STATUS, detail=detail)

class Missing(AppError):
    STATUS = 404        # status 404 (self.STATUS); detail null (a parameter)
```

#### Constant forms

| Field | Accepted |
|---|---|
| status | an integer literal; a dotted name ending in `HTTP_<3 digits>[_WORDS]`; `HTTPStatus.<NAME>`; a name resolving to a module- or class-level constant of these |
| detail, code | a string literal (concatenation and parentheses included); a name resolving to such a constant |

Anything else, f-strings included, is `null`.

#### Other fields

- `code`: the first of `code-attrs` along the linearization, else derived by `code-style`.
  `"screaming-snake"` equals `humps.decamelize(name).upper()` of pyhumps 3.8: `OAuthFailed` → `O_AUTH_FAILED`,
  `HTTPError` → `HTTP_ERROR`.
- `detail_hint`: set when detail is `null` and the first binding of a `detail-attrs` name is a constant.
- A class without a resolvable status is left out (`unresolved-status` diagnostic).

### 4.5 Raise sites

`raise X` / `raise X(...)` in a function adds to its **direct set**:

| `X` | Adds |
|---|---|
| an error class | that class |
| `A if c else B`, `A or B` | every branch |
| a call of a base class | an inline error (below) |
| a local assigned from the above | what was assigned |
| a parameter of the function | a raising parameter (4.6) |
| a call of a function annotated to return error classes | those classes |
| bare `raise`, or `raise e` of the handler's own name | nothing (a re-raise, 4.7) |
| anything else | nothing |

**Inline errors** take status and detail from the `status_code` / `detail` keywords or the first two positionals,
in the forms of 4.4.

- A non-constant status drops the site.
- An omitted detail is the status's reason phrase (CPython 3.13 `http.HTTPStatus`) for FastAPI/Starlette bases,
  else `null`.
- `detail=None`, and a status without a reason phrase, give `null`.

### 4.6 Calls

Every call in a function body adds an edge to what the callee resolves to.

- Calls in lambdas and comprehensions belong to the enclosing function.
- Decorators and parameter defaults are ignored.
- Unresolved callees are dropped.

| Callee | Resolves to |
|---|---|
| a scanned function, `module.f(...)` | that function |
| a scanned class `C(...)` | `C.__init__` |
| `C.m(...)` | `m` along C's bases, in the context of `C` |
| `self.m(...)`, `cls.m(...)` | `m` along the bases of the context class |
| `super().m(...)` | `m` along the bases after the defining class |
| `x.m(...)`, `x` typed as scanned class `C` | `m` in the context of `C` and of every scanned subclass |
| `x.m(...)`, `x` typed as a protocol `P` (`Protocol`, `Protocol[T]`) | `m` in every non-protocol class that has every method `P` declares or inherits; data members do not count |
| `x(...)`, `with x:`, `async with x:`, `x` typed as `C` | `__call__`, `__enter__`/`__exit__`, `__aenter__`/`__aexit__` |
| a nested function | that function; a function also calls every function defined directly inside it |

#### Types

Types are used only to resolve receivers (`x` in `x.m()`). They come from:

- annotations on parameters, assignments and class attributes;
- `x = C(...)` and `with C(...) as x`, also at module level and through imports;
- `self.attr = …` in `__init__`;
- return annotations of functions, methods, `@property` and `@cached_property`;
- `await x`, which has the type of `x`.

Annotations are read through `Optional`, `| None`, `Annotated`, strings and generic subscripts; a union yields each
member. A module-level type alias (`A = …`, `A: TypeAlias = …`, `type A = …`) stands for what it aliases.

#### Context classes

A method is analysed once per class that exposes it. The lookup key for an instance is `type(obj).__qualname__`.

```python
class Base:
    def run(self):
        self.step()         # under the key Sub.run, resolves to Sub.step

class Sub(Base):
    def step(self):
        raise NotFound()    # so errors(Sub.run) includes NotFound
```

#### Raising parameters

A function that raises one of its parameters contributes at each call site:

```python
def fail(error):
    raise error

def get(key):
    fail(NotFound())        # NotFound is added to get, on this line
```

- The bound argument, or the parameter's default, is added to the **caller** when it is an error class, a call of
  one, or an inline base-class call.
- The contribution sits on the line where the call starts.
- Pragmas on the `raise` or `def` line of the raising function, and `try` statements and swallowing decorators
  around its `raise`, filter the contribution for all callers.

#### Call-through

A call of one of `call-through` adds an edge to its first positional argument. Other function references passed as
arguments (`add_task(f)`) are not calls.

### 4.7 Masking

Sites in the **body** of a `try` (not its handlers, `else` or `finally`) are guarded by its handlers and by those of
enclosing `try` statements in the same function.

- A handler **re-raises** when its body has a bare `raise` or a `raise` of its own name (nested functions
  excluded). Otherwise it **swallows**.
- Handlers decide **in order**: the first one that includes an error either masks it (swallows) or lets it through
  (re-raises).
- `except*` is `except`.

| Handler catches | Includes |
|---|---|
| a scanned error class | it and its subclasses |
| a base class, `Exception`, `BaseException`, bare `except:` | every error |
| a tuple | what any member includes |
| anything else | nothing |

```python
try:
    load(key)               # guarded by both handlers
except NotFound:            # includes NotFound and swallows: masked
    return None
except Exception:
    raise                   # includes everything else, re-raises: passes through
```

- `with contextlib.suppress(A, B):` is a `try` with one swallowing handler.
- A raise inside a handler body is an ordinary site, guarded by the enclosing statements only.
- **Swallowing decorators.** A function decorated with one of `swallowing-decorators` is guarded, as a whole, by one
  swallowing handler. It catches what the decorator's first positional or `exception=` argument names, and
  `Exception` when there is none.

### 4.8 Ignoring errors

`ignore`, pragmas and the Python API share one grammar. The Rust and Python implementations agree on every input
(`tests/fixtures/pattern_cases.json`).

A pattern is trimmed; a trailing `+` is the subclass flag.

| Pattern | Matches |
|---|---|
| `100`–`599` | that status |
| `1xx`–`5xx` (any case) | that status class |
| one Python identifier | classes with that name, and errors with that code |
| identifiers joined by `.` or `:` | the class whose `module.qualname` it is (`:` reads as `.`) |

- With `+`, an identifier matches classes only, plus their subclasses. `+` on a status is invalid.
- Inline errors match status patterns only.
- Anything else is reported (`pattern` diagnostic) and matches nothing.

Pragmas apply to the physical line where a statement or expression starts:

| Comment | Effect |
|---|---|
| `# errata: ignore` | drops every site on the line |
| `# errata: ignore[NotFound, 5xx]` | drops matching errors only |

On a `def` line, the same applies to everything leaving the function.

### 4.9 Propagation

```
errors(f) = pragma_f(direct(f) ∪ ⋃ mask_edge(errors(g)) for each edge f→g) − ignore
```

The least fixed point over the call graph; recursion is an ordinary cycle.

## 5. Implementation requirements

| Requirement | How |
|---|---|
| Parallel, bounded | One file per task on scoped threads with an explicit stack; no global pool; the caller's thread never parses. A file's AST is dropped before the next is parsed; only interned facts survive. |
| Dense | Linking and propagation use integer ids and bit sets over strongly connected components. |
| Guard | Nesting limits come from the parser's own lexer; a file the guard cannot account for is rejected. The lexer entry points are undocumented upstream, so the adversarial tests gate every parser upgrade. |
| Deadline | Checked in every input-dependent loop. |
| Limits | `max-files`, 500 000 graph nodes, 5 000 000 edges, 64 MiB of propagation rows, 4 000 000 map pairs. Exceeding one gives an empty map and a `limit` diagnostic. Threads are clamped to the file count and to 64. |
| Linear | Name resolution is memoised and cycle-cut per scope and name. |
| Deterministic | The same output whatever the thread count and directory order. |
| Quiet failure | No print that panics on a closed stream; the map is written before any summary. |

## 6. Python layer

```python
import fastapi_errata

fastapi_errata.setup(app)                              # pre-generated map if present, else a runtime scan
fastapi_errata.setup(app, mode="prebuilt")             # never scan at runtime
fastapi_errata.setup(app, mode="runtime", ignore=["5xx"])
```

`setup` wraps `app.openapi` and does nothing else until a schema is built. It never raises.

**Map source**

| `mode` | Behaviour |
|---|---|
| `auto` (default) | the pre-generated file, else a runtime scan |
| `prebuilt` | the pre-generated file only |
| `runtime` | a runtime scan only |
| `off` (or `ERRATA_DISABLE=1`) | disabled |

The pre-generated file is looked up in order: `prebuilt=`, `$ERRATA_MAP`, the configured `output`, `errata.json`.

**Isolation.** Runtime scans run in a child interpreter (`isolate=True`), killed at the scan budget.
`isolate=False` scans in-process.

**Join.** Routes are enumerated as FastAPI does for OpenAPI. Each callable in a route's dependency tree becomes a
map key:

| Callable | Key |
|---|---|
| function | `__module__:__qualname__` |
| instance | its class and `__call__` |
| bound method | the class of its object |
| class | its `__init__` |
| `partial`, anything with `__wrapped__` | unwrapped first |

**Patch.** One response per status, whose schema is the error body: `detail`, plus `code` when there is one, as a
`const` when constant.

- Class errors are components named after the class; a name clash gets a numeric suffix.
- Several errors under one status become an `anyOf`.

**Hand-written responses** are merged, never overwritten.

- A schema already present, directly or inside a referenced union, is not added again. Schemas are compared by
  meaning.
- A `$ref` response is left alone.

**Once.** A schema is documented once, under a lock; concurrent callers wait for the finished document.

## 7. Configuration

`[tool.errata]` in `pyproject.toml`, or `errata.toml` (which wins). Every key is optional.

| Key | Default | Meaning |
|---|---|---|
| `src` | `"."` | directory holding the top-level packages |
| `include` | `["."]` | what to scan, relative to `src` |
| `exclude` | caches, virtualenvs, `migrations`, `tests` | what to skip; replaces the defaults |
| `base-classes` | FastAPI / Starlette `HTTPException` | exception types whose subclasses are HTTP errors |
| `status-attrs` | `["STATUS_CODE", "status_code"]` | class attributes holding the status |
| `detail-attrs` | `["DETAIL", "detail"]` | class attributes holding the detail |
| `code-attrs` | `["CODE", "code"]` | class attributes holding an explicit code |
| `code-style` | `"none"` | `"screaming-snake"` derives the code from the class name |
| `ignore` | `[]` | patterns left out everywhere |
| `call-through` | thread-pool helpers | callables that invoke their first argument |
| `swallowing-decorators` | `[]` | decorators that swallow exceptions (4.7) |
| `output` | `"errata.json"` | where `errata generate` writes the map |
| `threads` | `0` | `0` is `min(cores, 8)` |
| `max-file-size` | `1048576` | larger files are skipped |
| `max-files` | `100000` | more `*.py` files than this stops the scan; `0` disables |
| `timeout-ms` | `10000` | scan budget; `0` disables |

## 8. Limits

**Not seen.** A hand-written `responses=` covers these and is merged:

- dynamic dispatch through untyped values (`getattr`, dictionaries of callables);
- errors raised outside the scanned tree (middleware, third-party security schemes);
- exception handlers that translate non-HTTP exceptions;
- property bodies reached by attribute access;
- a raising parameter forwarded through another function's parameter;
- an endpoint wrapped by a decorator without `functools.wraps`.

**Over-reported:**

- value-dependent raises (`if not allow_none: raise NotFound`): use `# errata: ignore[NotFound]` on the call;
- a `return` inside `finally`, which swallows at runtime;
- method lookup is depth first, not C3; they differ only in diamond hierarchies.
