from app.validators import NoInit, Payload, StrictValidator, Validator


def build() -> Validator:
    return Validator({})


def build_strict() -> Validator:
    return StrictValidator({})


def build_no_init() -> NoInit:
    return NoInit()


def build_external() -> Payload:
    return Payload(name="x")
