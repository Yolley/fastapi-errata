"""`python -m fastapi_errata` and the `errata` console script: the native CLI, with the never-fail exit status."""

import sys

#: What the native command line returns: `0`, or `2` for a failure under `--strict`.
EXPECTED_STATUSES = frozenset({0, 2})


def _in_process(args: list[str]) -> int:
    try:
        from fastapi_errata import _native  # noqa: PLC0415 - imported on first use only
    except ImportError as error:
        print(f"errata: the native extension is not available, nothing was done ({error})", file=sys.stderr)
        return 0
    return int(_native.cli(args))


def _run(args: list[str], strict: bool) -> int:
    from fastapi_errata import _isolate  # noqa: PLC0415 - keeps `import fastapi_errata.__main__` free of subprocess

    command = _isolate.child_command(_isolate.CLI_SCRIPT, *args)
    if command is None:
        return _in_process(args)
    try:
        status = _isolate.run_cli(command)
    except OSError:
        return _in_process(args)
    if status in EXPECTED_STATUSES:
        return status
    print(f"errata: the scanner process {_isolate.describe_status(status)}; the run did not complete", file=sys.stderr)
    return 2 if strict else 0


def main(argv: list[str] | None = None) -> int:
    """Run the native command line with `argv` (default `sys.argv[1:]`) and return its exit status.

    The command runs in a child interpreter with this process's stdio, so that a crash in the scanner (a stack
    overflow, an out-of-memory kill) is an outcome rather than the end of the build step. The child's status is
    returned when it is one the command line uses (`0`, `2`); anything else (death by a signal, an unexpected
    status), and any exception here, is one line on stderr and status `0`, or `2` with `--strict`. When no child
    can be started, the command runs in-process. Without the native extension there is nothing to run; that is
    one line on stderr and status `0` even with `--strict`, because the command runs in image builds where
    documentation must never block the release.
    """
    args = sys.argv[1:] if argv is None else list(argv)
    strict = "--strict" in args
    try:
        return _run(args, strict)
    except (KeyboardInterrupt, SystemExit):
        raise
    except BaseException as error:  # the never-fail contract (spec §1); PanicException included
        print(
            f"errata: unexpected failure, the run did not complete ({type(error).__name__}: {error})", file=sys.stderr
        )
        return 2 if strict else 0


if __name__ == "__main__":
    raise SystemExit(main())
