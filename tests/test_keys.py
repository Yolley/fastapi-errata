"""Callable → map key, for every kind of callable FastAPI accepts as an endpoint or dependency."""

import functools
from typing import Any

import pytest

from fastapi_errata._routes import MAX_UNWRAP, callable_key, callable_keys

M = __name__


def plain() -> None: ...


def outer() -> Any:
    def inner() -> None: ...

    return inner


class Base:
    def method(self) -> None: ...

    def __call__(self) -> None: ...

    @classmethod
    def build(cls) -> None: ...

    @staticmethod
    def helper() -> None: ...

    class Nested:
        def __init__(self) -> None: ...


class Child(Base):
    pass


def decorate(func: Any) -> Any:
    @functools.wraps(func)
    def wrapper(*args: Any, **kwargs: Any) -> Any:
        return func(*args, **kwargs)

    return wrapper


def bare_decorate(func: Any) -> Any:
    """A decorator that keeps `__wrapped__` but not the name: both layers are keys."""

    def wrapper(*args: Any, **kwargs: Any) -> Any:
        return func(*args, **kwargs)

    wrapper.__wrapped__ = func  # type: ignore[attr-defined]
    return wrapper


@decorate
def decorated() -> None: ...


class WithDecoratedMethod:
    @bare_decorate
    def run(self) -> None: ...


@pytest.mark.parametrize(
    ("obj", "key"),
    [
        (plain, f"{M}:plain"),
        (outer(), f"{M}:outer.<locals>.inner"),
        (Base().method, f"{M}:Base.method"),
        (Child().method, f"{M}:Child.method"),
        (Base.build, f"{M}:Base.build"),
        (Child.build, f"{M}:Child.build"),
        (Child.helper, f"{M}:Base.helper"),
        (Base.method, f"{M}:Base.method"),
        (Base, f"{M}:Base.__init__"),
        (Child, f"{M}:Child.__init__"),
        (Base.Nested, f"{M}:Base.Nested.__init__"),
        (Base(), f"{M}:Base.__call__"),
        (Child(), f"{M}:Child.__call__"),
        (decorated, f"{M}:decorated"),
        (len, None),
        (functools.partial(plain), None),
    ],
)
def test_callable_key(obj: Any, key: str | None) -> None:
    assert callable_key(obj) == key


def test_partials_are_unwrapped() -> None:
    nested = functools.partial(functools.partial(plain), *())
    assert callable_keys(nested) == [f"{M}:plain"]
    assert callable_keys(functools.partial(Child().method)) == [f"{M}:Child.method"]
    assert callable_keys(functools.partial(Child)) == [f"{M}:Child.__init__"]


def test_wrapped_chain_yields_every_layer() -> None:
    def inner() -> None: ...

    keys = callable_keys(bare_decorate(bare_decorate(inner)))
    assert keys == [f"{M}:bare_decorate.<locals>.wrapper", f"{M}:test_wrapped_chain_yields_every_layer.<locals>.inner"]


def test_functools_wraps_layers_collapse_to_one_key() -> None:
    assert callable_keys(decorated) == [f"{M}:decorated"]


def test_bound_method_of_wrapped_function() -> None:
    # The bound method reports the wrapper's `__name__`; the unwrapped function carries the real qualname.
    keys = callable_keys(WithDecoratedMethod().run)
    assert keys == [f"{M}:WithDecoratedMethod.wrapper", f"{M}:WithDecoratedMethod.run"]


def test_wrapped_cycle_and_long_chains_are_bounded() -> None:
    def a() -> None: ...

    def b() -> None: ...

    a.__wrapped__ = b  # type: ignore[attr-defined]
    b.__wrapped__ = a  # type: ignore[attr-defined]
    assert len(callable_keys(a)) == 2

    chain: Any = plain
    for _ in range(MAX_UNWRAP * 3):
        chain = bare_decorate(chain)  # each layer is a distinct function object with the same qualname
    assert callable_keys(chain) == [f"{M}:bare_decorate.<locals>.wrapper"]  # bounded: `plain` is out of reach
    assert callable_keys(functools.partial(functools.partial(plain))) == [f"{M}:plain"]


def test_getattr_hooks_are_not_triggered() -> None:
    class Sneaky:
        def __getattr__(self, name: str) -> Any:
            raise AssertionError(f"looked up {name}")

        def __call__(self) -> None: ...

    assert callable_keys(Sneaky()) == [f"{M}:test_getattr_hooks_are_not_triggered.<locals>.Sneaky.__call__"]
