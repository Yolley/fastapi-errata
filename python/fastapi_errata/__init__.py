"""errata: document, in a FastAPI app's OpenAPI schema, the HTTP errors every route can return.

```python
import fastapi_errata

fastapi_errata.setup(app)  # pre-generated `errata.json` if present, else a runtime scan
```

Importing this package loads neither FastAPI nor the native extension; both are imported when first needed.
"""

from typing import Any

from fastapi_errata._model import ErrorInfo, ErrorMap, ScanResult, load
from fastapi_errata._patch import Report, document
from fastapi_errata._scan import scan
from fastapi_errata._setup import setup

__all__ = ["ErrorInfo", "ErrorMap", "Report", "ScanResult", "__version__", "document", "load", "scan", "setup"]

__version__: str


def __getattr__(name: str) -> Any:
    # Resolved lazily: the extension knows its version, and loading it is not free; a pure-Python install
    # (pre-generated mode only) falls back to the distribution metadata.
    if name != "__version__":
        raise AttributeError(f"module 'fastapi_errata' has no attribute {name!r}")
    try:
        from fastapi_errata import _native  # noqa: PLC0415 - imported on first use only

        version = str(_native.__version__)
    except ImportError:
        from importlib import metadata  # noqa: PLC0415 - imported on first use only

        try:
            version = metadata.version("fastapi-errata")
        except metadata.PackageNotFoundError:
            version = "0+unknown"
    globals()["__version__"] = version
    return version
