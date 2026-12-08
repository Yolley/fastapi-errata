# fastapi-errata

errata documents, in a FastAPI application's OpenAPI schema, **the HTTP errors every route can return**, by reading
the source code. Nobody lists error responses on route decorators any more.

```python
# before: written by hand, easy to forget, silently goes stale
@router.post("/orders", responses={403: {"model": Forbidden}, 409: {"model": OrderAlreadyPlaced}})
async def place_order(user: Annotated[User, Depends(current_user)], cart: Cart) -> Order: ...

# after: nothing on the route
@router.post("/orders")
async def place_order(user: Annotated[User, Depends(current_user)], cart: Cart) -> Order: ...
```

```python
import fastapi_errata

app = FastAPI(...)
fastapi_errata.setup(app)  # 401 NotAuthenticated (from the dependency), 403 Forbidden, 409 OrderAlreadyPlaced,
                           # 429 TooManyRequests (from the rate limiter): found, grouped by status, documented
```

## How it works

A Rust scanner parses the project, builds a call graph and computes, for every function, the set of HTTP errors it
can raise, following calls through services, class hierarchies, `try`/`except` blocks and error classes passed as
arguments. The result is a small JSON map, `"module:qualname" → errors`.

A thin Python layer joins that map with the running application: for each route FastAPI puts in the schema it walks
the route's real dependency tree (route, router and `include_router` level) and adds the union of the errors as
responses. Routes that are not in the OpenAPI document are never touched, because the join starts from the document.

`docs/architecture.md` is the full specification of the analysis.

## Install and configure

```console
pip install fastapi-errata
```

Wheels are published for Linux and macOS, x86_64 and arm64, CPython 3.11 and later. The package has no runtime
dependencies; it uses whatever FastAPI your application already has.

```toml
# pyproject.toml
[tool.errata]
include = ["app"]                    # what to scan, relative to the project root
code-style = "screaming-snake"       # OrderNotFound → ORDER_NOT_FOUND (matches pyhumps); omit if errors have no code
swallowing-decorators = ["myapp.lib.catch_exception"]  # decorators that catch and swallow around a function
output = "errata.json"               # where the pre-generated map goes
```

Error classes are found automatically: every class deriving, directly or not, from FastAPI's or Starlette's
`HTTPException`, and every inline `raise HTTPException(status_code=…, detail=…)`. Status, detail and code come from
what the class hands to the base initializer, or from its `STATUS_CODE` / `DETAIL` class attributes
(`status-attrs`, `detail-attrs`, `code-attrs` rename them).

### Two modes

| | When the scan runs | Cost at start-up | Use for |
|---|---|---|---|
| **Pre-generated** | `errata generate` during the image build | read one JSON file | production |
| **Runtime** | first `app.openapi()` call | one scan in a child process | development, fallback |

```dockerfile
# after the sources are copied; never fails the build
RUN errata generate --root /app
```

```python
fastapi_errata.setup(app)                       # "auto": the pre-generated map if present, else a runtime scan
fastapi_errata.setup(app, mode="prebuilt")      # never scan at runtime
fastapi_errata.setup(app, mode="runtime", isolate=False)  # scan in-process: faster by one interpreter start-up
```

`setup` only wraps `app.openapi`; call it before the application first builds its schema. The map is looked up at
`prebuilt=…`, then `$ERRATA_MAP`, then the configured `output`, then `./errata.json`. `ERRATA_DISABLE=1` turns
everything off without a deploy.

## Ignoring errors

One pattern grammar everywhere (configuration, comments, Python API):

| Pattern | Matches |
|---|---|
| `404`, `5xx` | a status, a status class |
| `OrderNotFound`, `ORDER_NOT_FOUND` | an error class by name, an error by code |
| `app.errors.OrderNotFound` | exactly that class |
| `BadGateway+` | the class and its subclasses |

```toml
[tool.errata]
ignore = ["5xx", "NotAuthenticated"]          # everywhere
```

```python
item = await get_one_item(query)              # errata: ignore[NotFound]   this call only
raise InternalOnly()                          # errata: ignore             this raise only

async def health() -> None:                   # errata: ignore             nothing leaves this function
    ...
```

```python
fastapi_errata.setup(app, ignore=["429"])     # this application instance only
```

Hand-written `responses=` keep working and are merged with what errata finds, so anything the analysis cannot see
(errors raised by middleware, by third-party security schemes) can still be declared on the route.

## Why is this error documented?

```console
$ errata why app.orders.router:place_order
409 app.orders.errors:OrderAlreadyPlaced
  app.orders.router:place_order (app/orders/router.py:41) calls
    app.orders.service:OrderService.place (app/orders/service.py:88) raises
```

## It never blocks a build or a launch

- `errata generate` exits `0` whatever happens; `--strict` opts into exit status `2` for CI.
- `fastapi_errata.setup` never raises: a problem is one warning on the `fastapi_errata` logger and an untouched
  schema.
- The scanner returns a report, not a result: unreadable files, syntax errors and internal panics shrink the map
  instead of failing the scan. A time budget (`timeout-ms`, 10 s) and hard limits bound every stage.
- Both start-up paths run the scanner in a supervised child process, so even a crash that cannot be caught
  in-process (stack overflow, out-of-memory kill) costs the documentation and nothing else.
- No `unsafe` code in the analysis; no `unwrap`, `expect` or `panic!` outside tests.

## Supply chain

The scanner is about 80 compiled crates, nearly all from the Python parser. What stands between a compromised
dependency and your credentials, strongest first:

- **In production, no compiled code runs.** With a pre-generated map the extension is never imported; the API
  process only reads a JSON file with stdlib-only Python. Use `mode="prebuilt"` so a missing map can never turn into
  a runtime scan.
- **Generate the map in a stage that has nothing to steal and nowhere to send it:**

  ```dockerfile
  FROM builder AS errata
  RUN --network=none errata generate --root /app --output /errata.json

  FROM runtime
  COPY --from=errata /errata.json /app/errata.json
  ```

- **The scanner's child process gets a minimal environment**: loader paths, temp directory and locale, none of the
  application's variables. This keeps secrets out of the most common payload (dump the environment and send it).
  It is not a sandbox: the child is still the same user, with the same files and network.
- **Releases are built without credentials.** CI compiles and tests with a read-only token; the publish job is the
  only one that can obtain PyPI's short-lived upload token, never checks the repository out, and only uploads what
  CI built. No API token is stored.
- **Policy on the tree itself**: exact versions with checksums in both lockfiles, nothing younger than 14 days,
  crates.io as the only source, RustSec advisories and a license allow-list (`deny.toml`), actions pinned to commits.

## Releasing

Set the version in `Cargo.toml` (`[workspace.package]`), merge, then push the tag `v<version>`. `publish.yml` runs
the whole CI, checks that every artifact carries the tagged version, and uploads four wheels (Linux and macOS,
x86_64 and arm64, one abi3 wheel each for CPython ≥ 3.11) and the sdist to PyPI through trusted publishing.
The one-time PyPI setup is described at the top of `.github/workflows/publish.yml`.

## Measured

Apple M-series laptop, release build, 20 runs, on two production FastAPI services: a large one (731 files, 2.5 MB of
Python, 2 770 functions, 284 API operations) and a small one (58 files).

| | Large service | Small service |
|---|---|---|
| `errata generate` (scan + write) | 28 ms, 19 MiB peak | 5 ms, 7 MiB peak |
| Start-up, pre-generated map (load + document 284 operations) | 7 ms | |
| Start-up, runtime scan in a child process | 54 ms | |
| Start-up, runtime scan in-process | 30 ms | |
| Map size | 100 KB | 1.5 KB |

On the large service it documents 270 of 284 operations with 855 status entries, where 22 operations had been
documented by hand. All three modes produce the same document.

## Limits

Static analysis of Python is an approximation; errata errs towards documenting an error a route could plausibly
return. It does not see dynamic dispatch through untyped values, property bodies reached by attribute access, or
endpoints wrapped by a decorator that does not use `functools.wraps`. It over-reports errors that depend on argument
values (`if not allow_none: raise NotFound`); a `# errata: ignore[NotFound]` on the call removes those. Setting
`exclude` replaces the default exclusions (`tests`, `migrations`, virtualenvs). The full list is in
`docs/architecture.md`, section 8.

## Development

```console
make develop      # build the extension into .venv
make test         # Rust unit tests, the analysis corpus, Python tests
make lint         # rustfmt, clippy, ruff, mypy
make bench ROOT=../my-service
make deps-audit   # no locked dependency younger than 14 days
make deps-deny    # advisories, sources, licenses (cargo-deny)
```

| Path | What |
|---|---|
| `crates/errata-core` | the analysis: one entry point, `scan()` |
| `crates/errata-cli` | the `errata` command |
| `crates/errata-py` | the CPython extension `fastapi_errata._native` |
| `python/fastapi_errata` | the FastAPI integration, no runtime dependencies |
| `tests/corpus` | 77 analysis cases, written from the specification, independent of the implementation |
| `tests/python` | tests of the Python layer |

**Dependency policy.** Nothing younger than 14 days enters a lockfile. `make deps-update` re-resolves both lockfiles
against a publish-date cutoff, `make deps-audit` verifies every locked version, and CI runs the audit.

## License

MIT. See `LICENSE`.
