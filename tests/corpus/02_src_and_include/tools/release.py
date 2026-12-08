from fastapi import HTTPException


def bump() -> None:
    raise HTTPException(status_code=500, detail="tools")
