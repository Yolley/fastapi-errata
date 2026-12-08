from fastapi import HTTPException


def serve() -> None:
    raise HTTPException(status_code=404, detail="service")
