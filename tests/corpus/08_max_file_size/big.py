from fastapi import HTTPException


def big() -> None:
    """This docstring only pads the file past the configured size limit. This docstring only pads the file past the configured size limit. This docstring only pads the file past the configured size limit. This docstring only pads the file past the configured size limit. This docstring only pads the file past the configured size limit. This docstring only pads the file past the configured size limit. """
    raise HTTPException(status_code=409, detail="big")
