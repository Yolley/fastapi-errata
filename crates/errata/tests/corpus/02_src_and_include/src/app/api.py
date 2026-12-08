from fastapi import HTTPException


def handler() -> None:
    raise HTTPException(status_code=404, detail="api")
