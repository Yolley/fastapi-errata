from fastapi import HTTPException


def not_found() -> None:
    raise HTTPException(status_code=404, detail="Not found")


def conflict() -> None:
    raise HTTPException(status_code=409, detail="Conflict")
