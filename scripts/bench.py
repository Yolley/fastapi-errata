#!/usr/bin/env python3
"""Time the scanner end to end: ``errata generate --root ROOT --stdout --quiet``, repeated.

Reports min / median / p95 wall time in milliseconds and the peak resident set size of the child process, plus the
number of files and bytes scanned when a ``--stats`` run reports them on stderr.

Example::

    python3 scripts/bench.py --binary target/release/errata --root ../my-service --runs 20 --warmup 3
    python3 scripts/bench.py --binary target/release/errata --root ../my-service --json > bench.json
"""

from __future__ import annotations

import argparse
import json
import math
import os
import re
import resource
import statistics
import subprocess
import sys
import time
from dataclasses import asdict, dataclass
from pathlib import Path
from typing import Any

# ru_maxrss is in bytes on macOS and in kibibytes on Linux and the BSDs.
MAXRSS_UNIT = 1 if sys.platform == "darwin" else 1024


@dataclass
class Sample:
    wall_ms: float
    maxrss_bytes: int | None
    exit_code: int


@dataclass
class Report:
    command: list[str]
    runs: int
    warmup: int
    min_ms: float
    median_ms: float
    p95_ms: float
    mean_ms: float
    max_ms: float
    peak_rss_bytes: int | None
    files: int | None
    bytes: int | None
    samples_ms: list[float]


def run_once(cmd: list[str]) -> Sample:
    """Run ``cmd`` with stdout and stderr discarded; measure wall time and the child's own peak RSS."""
    before = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
    start = time.perf_counter()
    proc = subprocess.Popen(cmd, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    if hasattr(os, "wait4"):
        _, status, usage = os.wait4(proc.pid, 0)
        wall = time.perf_counter() - start
        proc.returncode = os.waitstatus_to_exitcode(status)  # reaped here; keep Popen from waiting again
        maxrss: int | None = usage.ru_maxrss * MAXRSS_UNIT
    else:  # no wait4: RUSAGE_CHILDREN is a running maximum, so only a growth is attributable to this child
        proc.wait()
        wall = time.perf_counter() - start
        after = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        maxrss = after * MAXRSS_UNIT if after > before else None
    return Sample(wall * 1000.0, maxrss, proc.returncode)


def percentile(sorted_values: list[float], q: float) -> float:
    """Nearest-rank percentile of an already sorted, non-empty list."""
    rank = max(1, math.ceil(q / 100.0 * len(sorted_values)))
    return sorted_values[rank - 1]


def find_counter(data: Any, key: str) -> int | None:
    """Find an integer ``key`` anywhere in a decoded JSON value (the stats may be nested under "stats")."""
    if isinstance(data, dict):
        value = data.get(key)
        if isinstance(value, int) and not isinstance(value, bool):
            return value
        for child in data.values():
            found = find_counter(child, key)
            if found is not None:
                return found
    elif isinstance(data, list):
        for child in data:
            found = find_counter(child, key)
            if found is not None:
                return found
    return None


def parse_stats(stderr: str) -> tuple[int | None, int | None]:
    """Extract (files, bytes) from whatever ``--stats`` printed: JSON (whole or per line) or ``key: value`` text."""
    candidates = [stderr.strip(), *(line.strip() for line in stderr.splitlines())]
    for text in candidates:
        if not text.startswith(("{", "[")):
            continue
        try:
            data = json.loads(text)
        except json.JSONDecodeError:
            continue
        files, size = find_counter(data, "files"), find_counter(data, "bytes")
        if files is not None or size is not None:
            return files, size

    def find(key: str) -> re.Match[str] | None:
        return re.search(rf"\b{key}\b\"?\s*[:=]\s*(\d[\d_,]*)", stderr) or re.search(rf"(\d[\d_,]*) {key}\b", stderr)

    files_match, bytes_match = find("files"), find("bytes")

    def number(match: re.Match[str] | None) -> int | None:
        return int(re.sub(r"[_,]", "", match.group(1))) if match else None

    return number(files_match), number(bytes_match)


def stats_run(cmd: list[str]) -> tuple[int | None, int | None]:
    stats_cmd = [arg for arg in cmd if arg != "--quiet"] + ["--stats"]
    try:
        done = subprocess.run(
            stats_cmd,
            stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE,
            timeout=600,
            check=False,
        )
    except (OSError, subprocess.TimeoutExpired):
        return None, None
    return parse_stats(done.stderr.decode("utf-8", "replace"))


def human_bytes(value: int | None) -> str:
    if value is None:
        return "n/a"
    size = float(value)
    for unit in ("B", "KiB", "MiB", "GiB"):
        if size < 1024 or unit == "GiB":
            return f"{size:.1f} {unit}" if unit != "B" else f"{int(size)} B"
        size /= 1024
    return f"{value} B"


def parse_args(argv: list[str] | None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Benchmark `errata generate` on a project.")
    parser.add_argument("--binary", type=Path, required=True, help="path to the errata binary")
    parser.add_argument("--root", type=Path, required=True, help="project root to scan")
    parser.add_argument("--config", type=Path, default=None, help="configuration file passed to errata")
    parser.add_argument("--runs", type=int, default=20, help="measured runs (default: 20)")
    parser.add_argument("--warmup", type=int, default=3, help="unmeasured warm-up runs (default: 3)")
    parser.add_argument("--json", action="store_true", help="print a JSON report instead of text")
    args = parser.parse_args(argv)
    if args.runs < 1 or args.warmup < 0:
        parser.error("--runs must be >= 1 and --warmup >= 0")
    return args


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    binary = args.binary.resolve()
    if not binary.is_file() or not os.access(binary, os.X_OK):
        print(f"bench: not an executable file: {binary}", file=sys.stderr)
        return 2
    if not args.root.is_dir():
        print(f"bench: not a directory: {args.root}", file=sys.stderr)
        return 2

    cmd = [str(binary), "generate", "--root", str(args.root), "--stdout", "--quiet"]
    if args.config is not None:
        cmd += ["--config", str(args.config)]

    for _ in range(args.warmup):
        warm = run_once(cmd)
        if warm.exit_code != 0:
            print(f"bench: {' '.join(cmd)} exited with {warm.exit_code}", file=sys.stderr)
            return 2
    samples = [run_once(cmd) for _ in range(args.runs)]
    failed = [s for s in samples if s.exit_code != 0]
    if failed:
        print(f"bench: {len(failed)} of {len(samples)} runs exited non-zero", file=sys.stderr)
        return 2

    walls = sorted(s.wall_ms for s in samples)
    rss = [s.maxrss_bytes for s in samples if s.maxrss_bytes is not None]
    files, size = stats_run(cmd)
    report = Report(
        command=cmd,
        runs=args.runs,
        warmup=args.warmup,
        min_ms=walls[0],
        median_ms=statistics.median(walls),
        p95_ms=percentile(walls, 95),
        mean_ms=statistics.fmean(walls),
        max_ms=walls[-1],
        peak_rss_bytes=max(rss) if rss else None,
        files=files,
        bytes=size,
        samples_ms=[round(s.wall_ms, 3) for s in samples],
    )

    if args.json:
        print(json.dumps(asdict(report), indent=2))
        return 0
    print(f"command   {' '.join(cmd)}")
    print(f"runs      {report.runs} (+{report.warmup} warm-up)")
    print(
        f"wall      min {report.min_ms:.1f} ms   median {report.median_ms:.1f} ms   p95 {report.p95_ms:.1f} ms"
        f"   (mean {report.mean_ms:.1f}, max {report.max_ms:.1f})"
    )
    print(f"peak RSS  {human_bytes(report.peak_rss_bytes)}")
    scanned = "n/a" if report.files is None else f"{report.files} files"
    print(f"scanned   {scanned}, {human_bytes(report.bytes)}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
