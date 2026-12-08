from fastapi import HTTPException

from app.a import a


def b() -> None:
    a()
    raise HTTPException(status_code=409, detail="b")
