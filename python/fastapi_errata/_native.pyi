# Type stub of the PyO3 extension built from crates/errata-python; keep in step with its `#[pyfunction]`s.
import os

__version__: str
FORMAT_VERSION: int

def scan(
    root: str | os.PathLike[str],
    config_file: str | os.PathLike[str] | None = None,
    overrides: str | None = None,
) -> str: ...
def cli(args: list[str]) -> int: ...
