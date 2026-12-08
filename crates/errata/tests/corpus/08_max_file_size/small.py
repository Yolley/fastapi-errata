from fastapi import HTTPException


def small() -> None:
    raise HTTPException(status_code=404, detail="small")
