import hashlib
from typing import Annotated, Protocol

from botocore.exceptions import BotoCoreError, ClientError
from fastapi import Depends

from app.config import settings
from app.lib.errors import ServiceUnavailable
from app.lib.kms import kms_client


class Signer(Protocol):
    def sign(self, message: bytes) -> bytes: ...

    def public_key(self) -> bytes: ...


class KmsSigner:
    def __init__(self, key_id: str) -> None:
        self.key_id = key_id

    def sign(self, message: bytes) -> bytes:
        try:
            response = kms_client.sign(
                KeyId=self.key_id,
                Message=message,
                MessageType="RAW",
                SigningAlgorithm="ECDSA_SHA_256",
            )
        except (BotoCoreError, ClientError) as e:
            raise ServiceUnavailable() from e
        return response["Signature"]

    def public_key(self) -> bytes:
        try:
            response = kms_client.get_public_key(KeyId=self.key_id)
        except (BotoCoreError, ClientError) as e:
            raise ServiceUnavailable() from e
        return response["PublicKey"]


class LocalSigner:
    """Development signer: deterministic, never fails."""

    def sign(self, message: bytes) -> bytes:
        return hashlib.sha256(message).digest()

    def public_key(self) -> bytes:
        return b"local"


def provide_signer() -> Signer:
    if settings.environment == "local":
        return LocalSigner()
    return KmsSigner(settings.kms_key_id)


SignerDependency = Annotated[Signer, Depends(provide_signer)]
