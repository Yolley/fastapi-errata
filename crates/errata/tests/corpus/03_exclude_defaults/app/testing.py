from fastapi import HTTPException


def make_client() -> None:
    raise HTTPException(status_code=418, detail="testing")
