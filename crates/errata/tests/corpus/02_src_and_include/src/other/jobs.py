from fastapi import HTTPException


def job() -> None:
    raise HTTPException(status_code=410, detail="other")
