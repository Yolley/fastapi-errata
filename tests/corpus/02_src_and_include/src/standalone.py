from fastapi import HTTPException


def main() -> None:
    raise HTTPException(status_code=409, detail="standalone")
