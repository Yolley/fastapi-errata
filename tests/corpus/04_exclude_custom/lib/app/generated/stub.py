from fastapi import HTTPException


def stub() -> None:
    raise HTTPException(status_code=400, detail="nested generated")
