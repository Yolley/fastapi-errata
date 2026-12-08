# Dependency cooldown: nothing younger than this many days enters a lockfile.
MIN_AGE_DAYS ?= 14
CUTOFF := $(shell python3 -c "import datetime as d; print((d.datetime.now(d.UTC) - d.timedelta(days=$(MIN_AGE_DAYS))).strftime('%Y-%m-%dT00:00:00Z'))")

.DEFAULT_GOAL := help

.PHONY: help
help:  ## List the targets
	@grep -E '^[a-zA-Z_-]+:.*?## ' $(MAKEFILE_LIST) | awk 'BEGIN {FS = ":.*?## "}; {printf "  %-14s %s\n", $$1, $$2}'

.PHONY: fmt
fmt:  ## Format Rust and Python
	cargo fmt --all
	uv run ruff format python tests scripts
	uv run ruff check python tests scripts --fix

.PHONY: lint
lint:  ## Check formatting, clippy, ruff and mypy without changing files
	cargo fmt --all --check
	cargo clippy --workspace --all-targets --locked -- -D warnings
	uv run ruff format --check python tests scripts
	uv run ruff check python tests scripts
	uv run mypy

.PHONY: test
test: test-rust test-python  ## Run every test

.PHONY: test-rust
test-rust:  ## Rust unit tests and the analysis corpus
	cargo test --workspace --exclude errata-py --locked

.PHONY: test-python
test-python: develop  ## Tests of the Python layer, against the real extension
	uv run pytest

.PHONY: build
build:  ## Release build of the `errata` binary
	cargo build --release --locked -p errata-cli

.PHONY: develop
develop:  ## Build the extension into the local virtualenv
	uv sync --group dev
	uv run maturin develop --release --locked

.PHONY: wheel
wheel:  ## Build a release wheel into dist/
	uv run maturin build --release --locked --out dist

.PHONY: bench
bench: build  ## Time the scanner without its supervisor: make bench ROOT=../my-service
	ERRATA_WORKER=1 python3 scripts/bench.py --binary target/release/errata --root $(ROOT)

.PHONY: deps-audit
deps-audit:  ## Fail when a locked dependency is younger than MIN_AGE_DAYS
	python3 scripts/dep_age.py --min-days $(MIN_AGE_DAYS)

.PHONY: deps-deny
deps-deny:  ## Advisories, sources and licenses of the Rust dependency tree (needs cargo-deny)
	cargo deny --locked check

.PHONY: deps-update
deps-update:  ## Re-resolve both lockfiles against the cooldown cutoff (needs a nightly cargo)
	cargo +nightly generate-lockfile -Zunstable-options --publish-time $(CUTOFF)
	uv lock --upgrade --exclude-newer $(CUTOFF)
	@echo "Resolved against $(CUTOFF). Update [tool.uv] exclude-newer in pyproject.toml to match."
