from app.errors import BadRequest


def validate(payload: dict[str, str]) -> None:
    if not payload:
        raise BadRequest()
