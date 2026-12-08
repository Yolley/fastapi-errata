# fastapi-errata

Documents the HTTP errors every FastAPI route can return, in its OpenAPI schema, by reading the source code.

```python
# before: maintained by hand, goes stale
@router.post("/orders", responses={403: {"model": Forbidden}, 409: {"model": OrderAlreadyPlaced}})
async def place_order(user: Annotated[User, Depends(current_user)], cart: Cart) -> Order: ...

# after
@router.post("/orders")
async def place_order(user: Annotated[User, Depends(current_user)], cart: Cart) -> Order: ...
```

```python
import fastapi_errata

fastapi_errata.setup(app)  # 401 from the auth dependency, 403, 409, 429 from the rate limiter: all documented
```

A Rust scanner maps every function to the errors it can raise, following calls, class hierarchies and
`try`/`except`. At start-up that map is joined with each route's real dependency tree. Routes outside the OpenAPI
document are never touched. Rules and design: [docs/architecture.md](docs/architecture.md).

## Install

```console
pip install fastapi-errata
```

Wheels for Linux and macOS (x86_64, arm64), CPython ≥ 3.11. No runtime dependencies.

## Configure

```toml
# pyproject.toml
[tool.errata]
include = ["app"]
code-style = "screaming-snake"   # OrderNotFound → ORDER_NOT_FOUND; omit if your errors carry no code
```

Subclasses of FastAPI's or Starlette's `HTTPException` and inline `raise HTTPException(...)` are found
automatically. All keys: [docs/architecture.md](docs/architecture.md#7-configuration).

## Modes

| | Scan runs | Start-up cost |
|---|---|---|
| Pre-generated (production) | `errata generate` in the image build | reading one JSON file |
| Runtime (development) | first `app.openapi()` call, in a child process | one scan |

```dockerfile
RUN errata generate --root /app   # never fails the build
```

```python
fastapi_errata.setup(app)                    # the generated map if present, else a runtime scan
fastapi_errata.setup(app, mode="prebuilt")   # never scan at runtime
```

Call `setup` before the app first builds its schema. `ERRATA_DISABLE=1` turns it off.

## Ignore errors

| Pattern | Matches |
|---|---|
| `404`, `5xx` | a status, a status class |
| `OrderNotFound`, `ORDER_NOT_FOUND` | a class by name, an error by code |
| `app.errors.OrderNotFound` | exactly that class |
| `BadGateway+` | the class and its subclasses |

```toml
[tool.errata]
ignore = ["5xx"]                               # everywhere
```

```python
item = await get_one(query)                    # errata: ignore[NotFound]   this call
raise InternalOnly()                           # errata: ignore             this raise
async def health() -> None: ...                # errata: ignore             this function

fastapi_errata.setup(app, ignore=["429"])      # this app
```

Hand-written `responses=` still work and are merged.

## Why is this error documented?

```console
$ errata why app.orders.router:place_order
409 app.orders.errors:OrderAlreadyPlaced
  app.orders.router:place_order (app/orders/router.py:41) calls
    app.orders.service:OrderService.place (app/orders/service.py:88) raises
```

## Guarantees

- `errata generate` always exits `0` (`--strict`: `2` on problems). `setup` never raises.
- The scanner runs in a supervised child process: a crash or hang costs the documentation only.
- In pre-generated mode no compiled code runs in your application. Use `mode="prebuilt"`, and generate the map in
  a build stage without network or secrets (`RUN --network=none errata generate …`).

## Performance

On a 731-file service (2.5 MB of Python, 284 operations): scan 28 ms and 19 MiB peak; start-up 7 ms with a
pre-generated map, 54 ms with a runtime scan.

## Limits

Static analysis approximates. It misses dynamic dispatch through untyped values and endpoints wrapped by a
decorator without `functools.wraps`, and it over-reports errors that depend on argument values. Full list:
[docs/architecture.md](docs/architecture.md#8-limits).

## Development

```console
make develop      # build the extension into .venv
make test         # Rust tests, analysis corpus, Python tests
make lint         # rustfmt, clippy, ruff, mypy
make deps-audit   # no locked dependency younger than 14 days
```

Release: set the version in `Cargo.toml`, merge, push the tag `v<version>`. See `.github/workflows/publish.yml`.

MIT licensed.
