from fastapi import HTTPException


def package_level() -> None:
    raise HTTPException(status_code=404, detail="package")
