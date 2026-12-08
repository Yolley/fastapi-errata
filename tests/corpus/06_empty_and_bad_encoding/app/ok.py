from fastapi import HTTPException


def ok() -> None:
    raise HTTPException(status_code=404, detail="ok")
