from fastapi import HTTPException

from app.errors import ListingNotFound, NotFound, PaymentRequired


def qualified_colon() -> None:
    raise NotFound()  # errata: ignore[app.errors:NotFound]


def qualified_dot() -> None:
    raise NotFound()  # errata: ignore[app.errors.NotFound]


def wrong_module() -> None:
    raise NotFound()  # errata: ignore[app.other:NotFound]


def subclass_plus(flag: bool) -> None:
    raise ListingNotFound() if flag else NotFound()  # errata: ignore[NotFound+]


def without_plus(flag: bool) -> None:
    raise ListingNotFound() if flag else NotFound()  # errata: ignore[NotFound]


def by_code() -> None:
    raise PaymentRequired()  # errata: ignore[PAYMENT_REQUIRED]


def by_status_inline() -> None:
    raise HTTPException(status_code=409, detail="Inline conflict")  # errata: ignore[409]


def class_pattern_on_inline() -> None:
    raise HTTPException(status_code=404, detail="Inline")  # errata: ignore[NotFound]
