from fastapi import HTTPException


def c() -> None:
    raise HTTPException(status_code=410, detail="c")
