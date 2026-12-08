from fastapi import HTTPException


def upgrade() -> None:
    raise HTTPException(status_code=500, detail="migration")
