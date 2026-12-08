from fastapi import HTTPException


def deep() -> None:
    raise HTTPException(status_code=409, detail="deep")
