from fastapi import HTTPException


def fake() -> None:
    raise HTTPException(status_code=418, detail="tests now scanned")
