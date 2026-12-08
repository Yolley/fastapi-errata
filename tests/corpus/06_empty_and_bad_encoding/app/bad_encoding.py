from fastapi import HTTPException


def latin1() -> None:
    raise HTTPException(status_code=400, detail="Café closed")
