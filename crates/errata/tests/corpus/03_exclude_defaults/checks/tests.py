from fastapi import HTTPException


def run_checks() -> None:
    raise HTTPException(status_code=422, detail="checks")
