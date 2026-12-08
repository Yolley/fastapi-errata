# Analysis corpus

Test cases for the scanner, written from `docs/architecture.md` alone, never from the implementation or its output.
Each directory is a scan root: a small Python tree, an optional `errata.toml`, and `expected.json`.

```json
{
  "description": "the rule this case pins, with its spec section",
  "errors": {"NotFound": {"status": 404, "detail": "Not found"},
             "PaymentFailed": {"detail": null, "detail_hint": "Payment failed"}},
  "functions": {"app.views:get_item": ["NotFound", "400:Invalid input", "400:?"]},
  "absent": ["app.views:helper"]
}
```

- **Error id:** the class name (`module:name` if ambiguous); inline errors are `<status>:<detail>`, `?` for null.
- **`functions`:** the set for each listed key must match exactly; `[]` means absent.
- **`absent`:** keys that must not be in the map.
- **`errors`:** listed fields must equal the map entry; `null` also matches a missing key.
- Unlisted functions are unconstrained.

Cases are numbered by spec section: `0x` files, `1x` definitions, `2x` names, `3x` error classes, `4x` raise sites
and receivers, `5x` calls, `6x` masking, `7x` ignoring, `8x` configuration and limits; `mini_app` is a whole service.
Each case's `description` says what it pins.

Do not format or "fix" these files: unused imports, redefinitions, a syntax error
(`05_syntax_error/app/broken_syntax.py`) and a Latin-1 file (`06_empty_and_bad_encoding/app/bad_encoding.py`) are
the input. The harness is `crates/errata-core/tests/corpus.rs`.
