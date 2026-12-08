#!/usr/bin/env python3
"""Dependency cooldown audit: fail when a locked dependency is younger than N days.

Reads ``Cargo.lock`` (crates.io packages only; workspace, path and git crates are skipped) and, when present,
``uv.lock`` (PyPI packages only), looks up when each exact version was published, and reports the versions that are
younger than ``--min-days``.

Exit status: 0 when every version is old enough, 1 when some are too young, 2 when a lockfile could not be read or
a lookup failed (so a network problem never lets the gate pass silently).

A security fix cannot wait out the cooldown. ``dep_age_exceptions.toml`` next to this script (``--exceptions``)
lists the exact versions allowed early, each with the advisory that justifies it. An exception stops mattering once
its version is old enough, and the audit then says it can be deleted.

Publish times come from the crates.io API (``version.created_at``) and the PyPI JSON API (earliest
``upload_time_iso_8601`` among the release files). They are cached in a per-user directory
(``$XDG_CACHE_HOME/errata-dep-age``, else ``~/.cache/errata-dep-age``; ``--cache-dir`` overrides it), so reruns are
fast. The directory is created with mode ``0700`` and is used only when it is a real directory owned by the current
user: a cache another local user can write to could plant old publish dates and let a young version pass the gate.
When the directory is not safe the audit runs without a cache. crates.io asks API clients for at most one request per
second; ``--crates-interval`` enforces that.
"""

from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import stat
import sys
import threading
import time
import tomllib
import urllib.error
import urllib.parse
import urllib.request
from collections.abc import Callable
from concurrent.futures import ThreadPoolExecutor
from dataclasses import dataclass
from pathlib import Path
from typing import Any

USER_AGENT = "errata-dep-age (dependency cooldown audit)"
CRATES_IO_SOURCES = (
    "registry+https://github.com/rust-lang/crates.io-index",
    "sparse+https://index.crates.io/",
)
PYPI_REGISTRIES = ("https://pypi.org/simple", "https://pypi.org/simple/")
RETRYABLE_HTTP = {429, 500, 502, 503, 504}


@dataclass(frozen=True)
class Package:
    ecosystem: str  # "crates" or "pypi"
    name: str
    version: str


@dataclass(frozen=True)
class Result:
    package: Package
    published: dt.datetime | None
    error: str | None = None


class RateLimiter:
    """Spaces calls at least ``interval`` seconds apart across threads."""

    def __init__(self, interval: float) -> None:
        self._interval = interval
        self._lock = threading.Lock()
        self._next = 0.0

    def wait(self) -> None:
        if self._interval <= 0:
            return
        with self._lock:
            now = time.monotonic()
            start = max(now, self._next)
            self._next = start + self._interval
        delay = start - now
        if delay > 0:
            time.sleep(delay)


def read_cargo_lock(path: Path) -> list[Package]:
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    packages = []
    for entry in data.get("package", []):
        source = entry.get("source")
        if not source or not source.startswith(CRATES_IO_SOURCES):
            continue  # workspace member, path or git dependency, or another registry
        packages.append(Package("crates", entry["name"], entry["version"]))
    return packages


def read_uv_lock(path: Path) -> list[Package]:
    data = tomllib.loads(path.read_text(encoding="utf-8"))
    packages = []
    for entry in data.get("package", []):
        source = entry.get("source", {})
        if source.get("registry") not in PYPI_REGISTRIES or "version" not in entry:
            continue  # the project itself, editable, path, git or another index
        packages.append(Package("pypi", entry["name"], entry["version"]))
    return packages


def parse_time(value: str) -> dt.datetime:
    parsed = dt.datetime.fromisoformat(value.replace("Z", "+00:00"))
    return parsed if parsed.tzinfo else parsed.replace(tzinfo=dt.UTC)


def fetch_json(url: str, timeout: float, limiter: RateLimiter | None, attempts: int = 3) -> Any:
    request = urllib.request.Request(url, headers={"User-Agent": USER_AGENT, "Accept": "application/json"})
    for attempt in range(1, attempts + 1):
        if limiter is not None:
            limiter.wait()
        try:
            with urllib.request.urlopen(request, timeout=timeout) as response:
                return json.load(response)
        except urllib.error.HTTPError as exc:
            if exc.code not in RETRYABLE_HTTP or attempt == attempts:
                raise
        except (urllib.error.URLError, TimeoutError):
            if attempt == attempts:
                raise
        time.sleep(attempt)
    raise RuntimeError("unreachable")


def crates_published(pkg: Package, timeout: float, limiter: RateLimiter) -> dt.datetime:
    name = urllib.parse.quote(pkg.name, safe="")
    version = urllib.parse.quote(pkg.version, safe="")
    data = fetch_json(f"https://crates.io/api/v1/crates/{name}/{version}", timeout, limiter)
    return parse_time(data["version"]["created_at"])


def pypi_published(pkg: Package, timeout: float, limiter: RateLimiter) -> dt.datetime:
    name = urllib.parse.quote(pkg.name, safe="")
    version = urllib.parse.quote(pkg.version, safe="")
    data = fetch_json(f"https://pypi.org/pypi/{name}/{version}/json", timeout, None)
    times = [parse_time(f["upload_time_iso_8601"]) for f in data.get("urls", []) if f.get("upload_time_iso_8601")]
    if not times:
        raise ValueError("no release files listed")
    return min(times)


def default_cache_dir() -> Path:
    base = os.environ.get("XDG_CACHE_HOME") or str(Path.home() / ".cache")
    return Path(base) / "errata-dep-age"


def private_cache_dir(path: Path) -> tuple[Path | None, str | None]:
    """Create ``path`` with mode 0700 if needed; return it only when it is a directory this user owns.

    Returns ``(path, None)`` when the cache may be used, ``(None, reason)`` otherwise.
    """
    try:
        path.parent.mkdir(parents=True, exist_ok=True)
        path.mkdir(mode=0o700, exist_ok=True)
        info = path.lstat()  # never follow a symlink planted in place of the directory
    except OSError as exc:
        return None, f"cannot create {path}: {exc}"
    if not stat.S_ISDIR(info.st_mode):
        return None, f"{path} is not a directory"
    getuid = getattr(os, "getuid", None)  # absent on Windows, where the directory lives under the user profile
    if getuid is not None and info.st_uid != getuid():
        return None, f"{path} is owned by uid {info.st_uid}, not by the current user"
    if stat.S_IMODE(info.st_mode) & 0o077:
        try:
            os.chmod(path, 0o700)
        except OSError as exc:
            return None, f"cannot restrict the permissions of {path}: {exc}"
    return path, None


def cache_path(cache_dir: Path, pkg: Package) -> Path:
    digest = hashlib.sha256(f"{pkg.ecosystem}\0{pkg.name}\0{pkg.version}".encode()).hexdigest()[:32]
    return cache_dir / f"{pkg.ecosystem}-{digest}.json"


def cache_get(cache_dir: Path | None, pkg: Package, ttl_s: float) -> dt.datetime | None:
    if cache_dir is None:
        return None
    path = cache_path(cache_dir, pkg)
    try:
        if ttl_s <= 0 or time.time() - path.stat().st_mtime > ttl_s:
            return None
        entry = json.loads(path.read_text(encoding="utf-8"))
        if entry.get("name") != pkg.name or entry.get("version") != pkg.version:
            return None
        return parse_time(entry["published"])
    except (OSError, ValueError, KeyError, TypeError):
        return None


def cache_put(cache_dir: Path | None, pkg: Package, published: dt.datetime) -> None:
    if cache_dir is None:
        return
    try:
        target = cache_path(cache_dir, pkg)
        tmp = target.with_suffix(f".{threading.get_ident()}.tmp")
        entry = {"name": pkg.name, "version": pkg.version, "published": published.isoformat()}
        tmp.write_text(json.dumps(entry), encoding="utf-8")
        tmp.replace(target)
    except OSError:
        pass  # a cache is an optimisation only


def lookup(
    pkg: Package,
    timeout: float,
    ttl_s: float,
    limiters: dict[str, RateLimiter],
    cache_dir: Path | None,
) -> Result:
    cached = cache_get(cache_dir, pkg, ttl_s)
    if cached is not None:
        return Result(pkg, cached)
    fetchers: dict[str, Callable[[Package, float, RateLimiter], dt.datetime]] = {
        "crates": crates_published,
        "pypi": pypi_published,
    }
    try:
        published = fetchers[pkg.ecosystem](pkg, timeout, limiters[pkg.ecosystem])
    except urllib.error.HTTPError as exc:
        return Result(pkg, None, f"HTTP {exc.code}")
    except (urllib.error.URLError, TimeoutError, OSError) as exc:
        return Result(pkg, None, f"network error: {exc}")
    except (ValueError, KeyError, TypeError) as exc:
        return Result(pkg, None, f"unexpected response: {exc}")
    cache_put(cache_dir, pkg, published)
    return Result(pkg, published)


def table(rows: list[tuple[str, ...]], header: tuple[str, ...]) -> str:
    widths = [max(len(r[i]) for r in [header, *rows]) for i in range(len(header))]
    fmt = "  ".join(f"{{:<{w}}}" for w in widths)
    lines = [fmt.format(*header), fmt.format(*("-" * w for w in widths))]
    lines += [fmt.format(*r) for r in rows]
    return "\n".join(line.rstrip() for line in lines)


def read_exceptions(path: Path) -> dict[Package, str]:
    """Versions allowed before the cooldown has passed, with the reason given for each."""
    with path.open("rb") as handle:
        entries = tomllib.load(handle).get("exception", [])
    exceptions: dict[Package, str] = {}
    for entry in entries:
        reason = str(entry["reason"]).strip()
        if not reason:
            raise KeyError("an exception needs a non-empty `reason`")
        exceptions[Package(str(entry["ecosystem"]), str(entry["name"]), str(entry["version"]))] = reason
    return exceptions


def label(pkg: Package) -> str:
    return f"{pkg.name} ({'crate' if pkg.ecosystem == 'crates' else 'pypi'})"


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Fail when a locked dependency is younger than --min-days.")
    parser.add_argument("--min-days", type=int, default=14, help="minimum age in days (default: 14)")
    parser.add_argument("--cargo-lock", type=Path, default=Path("Cargo.lock"), help="default: Cargo.lock")
    parser.add_argument(
        "--uv-lock",
        type=Path,
        default=None,
        help="must exist when given (default: uv.lock, read when present)",
    )
    parser.add_argument(
        "--as-of",
        type=dt.date.fromisoformat,
        default=None,
        help="reference date YYYY-MM-DD, 00:00 UTC (default: now)",
    )
    parser.add_argument("--workers", type=int, default=8, help="concurrent lookups (default: 8)")
    parser.add_argument("--timeout", type=float, default=15.0, help="per-request timeout in seconds (default: 15)")
    parser.add_argument(
        "--crates-interval",
        type=float,
        default=1.0,
        help="minimum seconds between crates.io requests, per its data-access policy (default: 1.0)",
    )
    parser.add_argument("--cache-ttl-hours", type=float, default=24.0, help="0 disables the cache (default: 24)")
    parser.add_argument(
        "--cache-dir",
        type=Path,
        default=None,
        help="per-user cache directory, mode 0700 (default: $XDG_CACHE_HOME/errata-dep-age or ~/.cache/errata-dep-age)",
    )
    parser.add_argument("--youngest", type=int, default=0, metavar="N", help="also list the N youngest versions")
    parser.add_argument(
        "--exceptions",
        type=Path,
        default=None,
        help="versions allowed early; must exist when given (default: dep_age_exceptions.toml next to this script)",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    as_of: dt.date | None = args.as_of
    now = dt.datetime.now(dt.UTC) if as_of is None else dt.datetime.combine(as_of, dt.time.min, tzinfo=dt.UTC)

    packages: list[Package] = []
    uv_lock: Path | None = args.uv_lock
    if uv_lock is None and Path("uv.lock").exists():
        uv_lock = Path("uv.lock")
    exceptions_file: Path | None = args.exceptions
    if exceptions_file is None and Path(__file__).with_name("dep_age_exceptions.toml").exists():
        exceptions_file = Path(__file__).with_name("dep_age_exceptions.toml")
    try:
        packages += read_cargo_lock(args.cargo_lock)
        if uv_lock is not None:
            packages += read_uv_lock(uv_lock)
        exceptions = read_exceptions(exceptions_file) if exceptions_file is not None else {}
    except (OSError, tomllib.TOMLDecodeError, KeyError, TypeError) as exc:
        print(f"dep_age: cannot read lockfile or exceptions: {exc}", file=sys.stderr)
        return 2
    packages = sorted(set(packages), key=lambda p: (p.ecosystem, p.name, p.version))

    limiters = {"crates": RateLimiter(args.crates_interval), "pypi": RateLimiter(0)}
    ttl_s = args.cache_ttl_hours * 3600
    cache_dir: Path | None = None
    if ttl_s > 0:
        cache_dir, problem = private_cache_dir(args.cache_dir or default_cache_dir())
        if problem is not None:
            print(f"dep_age: not using the cache: {problem}", file=sys.stderr)
    with ThreadPoolExecutor(max_workers=max(1, args.workers)) as pool:
        results = list(pool.map(lambda p: lookup(p, args.timeout, ttl_s, limiters, cache_dir), packages))

    failed = [r for r in results if r.published is None]
    dated = [(r, (now - r.published).total_seconds() / 86400) for r in results if r.published is not None]
    too_young = sorted(((r, age) for r, age in dated if age < args.min_days), key=lambda item: item[1])
    young = [(r, age) for r, age in too_young if r.package not in exceptions]
    excepted = [(r, age) for r, age in too_young if r.package in exceptions]
    stale = sorted(set(exceptions) - {r.package for r, _ in excepted}, key=lambda p: (p.ecosystem, p.name, p.version))
    header = ("name", "version", "published (UTC)", "age (days)")

    def row(r: Result, age: float) -> tuple[str, ...]:
        published = r.published.strftime("%Y-%m-%d %H:%M") if r.published else "?"
        return (label(r.package), r.package.version, published, f"{age:.1f}")

    if young:
        print(f"Versions younger than {args.min_days} days:\n")
        print(table([row(r, age) for r, age in young], header))
        print()
    for r, age in excepted:
        print(f"allowed early: {label(r.package)} {r.package.version}, {age:.1f} days old: {exceptions[r.package]}")
    for package in stale:
        print(f"exception no longer needed, delete it: {label(package)} {package.version}")
    if excepted or stale:
        print()
    if args.youngest > 0 and dated:
        print(f"Youngest {min(args.youngest, len(dated))} versions:\n")
        youngest = sorted(dated, key=lambda item: item[1])[: args.youngest]
        print(table([row(r, age) for r, age in youngest], header))
        print()
    for r in failed:
        print(f"lookup failed: {label(r.package)} {r.package.version}: {r.error}", file=sys.stderr)

    crates = sum(p.ecosystem == "crates" for p in packages)
    print(
        f"dep_age: {len(packages)} versions checked ({crates} crates, {len(packages) - crates} PyPI) as of "
        f"{now:%Y-%m-%d}: {len(young)} younger than {args.min_days} days, {len(excepted)} allowed early, "
        f"{len(failed)} lookups failed"
    )
    if failed:
        return 2
    return 1 if young else 0


if __name__ == "__main__":
    sys.exit(main())
