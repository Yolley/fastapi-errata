from app.callables import AsyncGuard, Guard, Validator, async_section, locked_section, validate


def call_typed_parameter(validator: Validator) -> None:
    validator({})


def call_constructed() -> None:
    validator = Validator()
    validator({})


def call_module_instance() -> None:
    validate({})


def call_untyped(validator) -> None:
    validator({})


def call_the_class_itself() -> None:
    Validator()


def with_typed_parameter(guard: Guard) -> None:
    with guard:
        pass


def with_constructor() -> None:
    with Guard():
        pass


def with_constructor_as_target() -> None:
    with Guard() as guard:
        print(guard)


async def async_with_typed_parameter(guard: AsyncGuard) -> None:
    async with guard:
        pass


async def async_with_on_sync_class(guard: Guard) -> None:
    async with guard:
        pass


def with_on_async_class(guard: AsyncGuard) -> None:
    with guard:
        pass


def with_untyped(guard) -> None:
    with guard:
        pass


def with_contextmanager_function() -> None:
    with locked_section(False):
        pass


async def async_with_contextmanager_function() -> None:
    async with async_section(False):
        pass
