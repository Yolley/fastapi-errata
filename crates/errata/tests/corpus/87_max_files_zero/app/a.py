from fastapi import HTTPException


def a() -> None:
    raise HTTPException(status_code=404, detail="a")
