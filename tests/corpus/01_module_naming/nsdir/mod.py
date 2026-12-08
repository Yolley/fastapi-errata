from fastapi import HTTPException


def namespaced() -> None:
    raise HTTPException(400, "namespaced")
