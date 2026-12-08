from fastapi import HTTPException


def view() -> None:
    raise HTTPException(status_code=404, detail="views")
