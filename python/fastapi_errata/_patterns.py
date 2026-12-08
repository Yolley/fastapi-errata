"""Error patterns (spec §4.8): the grammar shared by `ignore`, pragmas and the scanner configuration.

The Rust implementation must agree on every input; `tests/python/fixtures/pattern_cases.json` is the shared table.
"""

import logging
from collections.abc import Callable, Iterable

from fastapi_errata._model import ErrorInfo

logger = logging.getLogger("fastapi_errata")

Matcher = Callable[[ErrorInfo], bool]

#: Unicode `White_Space`, which is what Rust's `str::trim` removes. Python's own `str.strip()` also removes
#: U+001C to U+001F, so it is not used: the two implementations would disagree on `"\x1f404"`.
WHITESPACE = (
    "\t\n\x0b\x0c\r \x85\xa0\u1680"
    "\u2000\u2001\u2002\u2003\u2004\u2005\u2006\u2007\u2008\u2009\u200a\u2028\u2029\u202f\u205f\u3000"
)
_DIGITS = "0123456789"


def _last_segment(qualified: str) -> str:
    return qualified.rpartition(":")[2].rpartition(".")[2]


def _dotted(qualified: str) -> str:
    return qualified.replace(":", ".")


def _segments(body: str) -> list[str] | None:
    """`body` split on `.` and `:`, when every segment is a Python identifier; `None` otherwise."""
    segments = body.replace(":", ".").split(".")
    return segments if all(segment.isidentifier() for segment in segments) else None


def _status_pattern(body: str) -> Matcher | None:
    if len(body) != 3:
        return None
    if all(character in _DIGITS for character in body):
        status = int(body)
        return (lambda error: error.status == status) if 100 <= status <= 599 else None
    if body[0] in "12345" and body[1] in "xX" and body[2] in "xX":
        hundred = int(body[0])
        return lambda error: error.status // 100 == hundred
    return None


def parse(pattern: str) -> Matcher | None:
    """Compile one pattern; `None` when it is not in the grammar.

    The pattern is trimmed; a trailing `+`, possibly preceded by whitespace, is the subclass flag. What remains is
    a status (`100` to `599`), a status class (`1xx` to `5xx`, any case), one identifier (class name or code), or
    several identifiers joined by `.` or `:`, which are interchangeable. Rules that are easy to get wrong:

    - The subclass flag is invalid on a status pattern, and restricts an identifier to classes: `NOT_FOUND+` never
      matches a code.
    - A bare identifier matches a class by its last name segment *or* an error by its code. The grammar tells a
      code from a class name only by convention, so both are tried rather than guessing from letter case.
    - Inline errors have neither class nor code: only status patterns match them.
    - Digits are ASCII only, and identifiers follow `str.isidentifier`, so `٤٠٤` is not a status but `Ärger` is a
      name.
    """
    if not isinstance(pattern, str):
        return None
    text = pattern.strip(WHITESPACE)
    subclasses = text.endswith("+")
    body = text[:-1].rstrip(WHITESPACE) if subclasses else text
    status = _status_pattern(body)
    if status is not None:
        return None if subclasses else status
    segments = _segments(body)
    if segments is None:
        return None
    if len(segments) == 1:
        name = segments[0]
        if subclasses:
            return lambda error: (
                error.name is not None
                and (_last_segment(error.name) == name or any(_last_segment(base) == name for base in error.bases))
            )
        return lambda error: error.name is not None and (_last_segment(error.name) == name or error.code == name)
    # `app.errors.ListingNotFound` cannot be split into module and qualname without knowing the modules, so both
    # sides are compared with every `:` read as `.`.
    wanted = ".".join(segments)

    def matches(error: ErrorInfo) -> bool:
        if error.name is None:
            return False
        if f"{error.module}.{error.name}" == wanted:
            return True
        return subclasses and any(_dotted(base) == wanted for base in error.bases)

    return matches


def compile_patterns(patterns: Iterable[str] | str) -> Matcher | None:
    """One matcher for several patterns; `None` when none is valid.

    Each invalid pattern is logged once, here, and matches nothing.
    """
    if isinstance(patterns, str):
        patterns = (patterns,)
    matchers: list[Matcher] = []
    for pattern in patterns:
        matcher = parse(pattern)
        if matcher is None:
            logger.warning("errata: ignoring invalid error pattern %r", pattern)
        else:
            matchers.append(matcher)
    if not matchers:
        return None
    return lambda error: any(matcher(error) for matcher in matchers)
