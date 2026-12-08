from fastapi import HTTPException

from app.errors import (
    BothCodes,
    CodeFromConstant,
    ExplicitCode,
    FStringCode,
    InheritsCode,
    LowerCode,
    NoCode,
)


def raise_no_code() -> None:
    raise NoCode()


def raise_explicit_code() -> None:
    raise ExplicitCode()


def raise_lower_code() -> None:
    raise LowerCode()


def raise_both_codes() -> None:
    raise BothCodes()


def raise_code_from_constant() -> None:
    raise CodeFromConstant()


def raise_inherits_code() -> None:
    raise InheritsCode()


def raise_f_string_code() -> None:
    raise FStringCode()


def inline() -> None:
    raise HTTPException(status_code=400, detail="Inline")
