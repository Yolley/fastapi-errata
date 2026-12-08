from fastapi import HTTPException


def shim() -> None:
    raise HTTPException(status_code=410, detail="compat")
