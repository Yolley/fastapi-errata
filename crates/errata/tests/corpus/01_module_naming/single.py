from fastapi import HTTPException


def top() -> None:
    raise HTTPException(status_code=410, detail="top")
