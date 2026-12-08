from app.util import clean, validate


def create(payload: dict[str, str]) -> None:
    validate(payload)


def tidy() -> None:
    clean.clean()
