from app.common import *


def find() -> None:
    raise NotFound()


def lock() -> None:
    raise ItemLocked()


def teapot() -> None:
    raise HTTPException(status_code=status.HTTP_418_IM_A_TEAPOT, detail="teapot")
