from app.factory import Factory, StrictFactory


def via_class() -> Factory:
    return Factory.create("x")


def via_subclass() -> Factory:
    return StrictFactory.create("x")


def via_static() -> int:
    return Factory.parse("x")


def via_instance(factory: StrictFactory) -> int:
    return factory.load("x")
