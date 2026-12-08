from fastapi import HTTPException


def old_view() -> None:
    raise HTTPException(status_code=410, detail="old")
