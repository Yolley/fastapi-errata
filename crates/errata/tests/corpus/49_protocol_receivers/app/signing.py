from typing import Protocol, TypeVar

import typing_extensions

from app.errors import BadRequest, Conflict, Gone, Locked, NotFound, ServiceUnavailable

T = TypeVar("T")


class Signer(Protocol):
    key_id: str

    def sign(self, message: bytes) -> bytes: ...

    def public_key(self) -> bytes: ...


class KmsSigner:
    key_id = "alias/payouts"

    def sign(self, message: bytes) -> bytes:
        raise ServiceUnavailable()

    def public_key(self) -> bytes:
        raise ServiceUnavailable()


class LocalSigner:
    def sign(self, message: bytes) -> bytes:
        return message

    def public_key(self) -> bytes:
        return b""


class SignOnly:
    """Defines only some of the protocol's methods: not a Signer."""

    def sign(self, message: bytes) -> bytes:
        raise Conflict()


class SigningMixin:
    def sign(self, message: bytes) -> bytes:
        raise Gone()


class MixinSigner(SigningMixin):
    """Inherits sign, defines public_key: a Signer."""

    def public_key(self) -> bytes:
        return b""


class ExplicitSigner(Signer):
    """Subclasses the protocol without listing Protocol: a regular class that inherits public_key."""

    def sign(self, message: bytes) -> bytes:
        raise BadRequest()


class RotatingSigner(Signer, Protocol):
    def rotate(self) -> None: ...


class HsmSigner:
    def sign(self, message: bytes) -> bytes:
        raise Locked()

    def public_key(self) -> bytes:
        return b""

    def rotate(self) -> None:
        raise Locked()


class Verifier(typing_extensions.Protocol):
    def verify(self, signature: bytes) -> bool: ...


class KmsVerifier:
    def verify(self, signature: bytes) -> bool:
        raise ServiceUnavailable()


class Repository(Protocol[T]):
    def get(self, key: int) -> T: ...


class SqlRepository:
    def get(self, key: int) -> bytes:
        raise NotFound()
