from fastapi import HTTPException


def fake_endpoint() -> None:
    raise HTTPException(status_code=500, detail="test double")
