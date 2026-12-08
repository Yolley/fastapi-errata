from fastapi import HTTPException


def override() -> None:
    raise HTTPException(status_code=500, detail="conftest")
