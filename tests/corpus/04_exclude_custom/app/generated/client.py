from fastapi import HTTPException


def call() -> None:
    raise HTTPException(status_code=502, detail="generated")
