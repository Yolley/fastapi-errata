from app import errors, other


def gone_both(flag: bool) -> None:
    raise errors.Gone() if flag else other.Gone()


def gone_forever() -> None:
    raise errors.GoneForever()


def legacy_both(flag: bool) -> None:
    raise errors.Legacy() if flag else other.Legacy()


def deprecated_both(flag: bool) -> None:
    raise errors.Deprecated() if flag else other.Deprecated()


def bad_gateway_family(flag: bool) -> None:
    raise errors.BadGateway() if flag else errors.UpstreamTimeout()


def locked_all(kind: int) -> None:
    if kind == 0:
        raise errors.Locked()
    if kind == 1:
        raise other.Locked()
    raise other.StillLocked()
