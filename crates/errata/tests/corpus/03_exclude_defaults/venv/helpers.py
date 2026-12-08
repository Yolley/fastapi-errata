from fastapi import HTTPException


def helper() -> None:
    raise HTTPException(status_code=500, detail="venv")
