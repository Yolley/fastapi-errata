from fastapi import HTTPException, status
from starlette.exceptions import HTTPException as StarletteHTTPException

from app.messages import ITEM_GONE


def keywords() -> None:
    raise HTTPException(status_code=404, detail="Item not found")


def positional() -> None:
    raise HTTPException(404, "Item not found")


def mixed() -> None:
    raise HTTPException(404, detail="Item not found")


def status_constant() -> None:
    raise HTTPException(status_code=status.HTTP_409_CONFLICT, detail="Already exists")


def fstring_detail(item_id: int) -> None:
    raise HTTPException(status_code=400, detail=f"Bad item {item_id}")


def dict_detail() -> None:
    raise HTTPException(status_code=400, detail={"field": "name", "error": "missing"})


def no_detail() -> None:
    raise HTTPException(status_code=401)


def constant_detail() -> None:
    raise HTTPException(status_code=410, detail=ITEM_GONE)


def with_headers() -> None:
    raise HTTPException(
        status_code=401,
        detail="Login required",
        headers={"WWW-Authenticate": "Bearer"},
    )


def starlette_base() -> None:
    raise StarletteHTTPException(status_code=503, detail="Maintenance")


def implicit_concat() -> None:
    raise HTTPException(status_code=400, detail=("Value too " "long"))


def from_none() -> None:
    raise HTTPException(422, "Unprocessable") from None


def dynamic_status(code: int) -> None:
    raise HTTPException(status_code=code, detail="Dynamic")
