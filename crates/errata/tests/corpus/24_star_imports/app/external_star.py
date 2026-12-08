from fastapi.exceptions import *


def external() -> None:
    raise HTTPException(status_code=400, detail="from an unscanned star import")
