from app.signing import RotatingSigner, Repository, Signer, SignOnly, Verifier


def sign_payload(signer: Signer, payload: bytes) -> bytes:
    return signer.sign(payload)


def read_public_key(signer: Signer) -> bytes:
    return signer.public_key()


def optional_protocol(signer: Signer | None) -> bytes:
    if signer is None:
        return b""
    return signer.public_key()


def rotate(signer: RotatingSigner) -> None:
    signer.sign(b"")
    signer.rotate()


def verify(verifier: Verifier, signature: bytes) -> bool:
    return verifier.verify(signature)


def load(repository: Repository[bytes]) -> bytes:
    return repository.get(1)


def concrete(signer: SignOnly) -> bytes:
    return signer.sign(b"")


class Payouts:
    def __init__(self, signer: Signer) -> None:
        self.signer = signer

    def approve(self, payload: bytes) -> bytes:
        return self.signer.sign(payload)
