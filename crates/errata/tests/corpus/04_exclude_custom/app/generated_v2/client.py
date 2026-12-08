from fastapi import HTTPException


def call() -> None:
    raise HTTPException(status_code=409, detail="generated v2")
