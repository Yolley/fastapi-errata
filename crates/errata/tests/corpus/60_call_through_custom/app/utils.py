from collections.abc import Callable
from typing import TypeVar

from fastapi import HTTPException

T = TypeVar("T")


def retry(fn: Callable[..., T], *args: object, attempts: int = 3) -> T:
    for _ in range(attempts):
        try:
            return fn(*args)
        except TimeoutError:
            continue
    raise HTTPException(status_code=503, detail="Retries exhausted")
