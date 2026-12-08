# Analysis corpus

Independent test cases for the scanner, derived from the specification (`docs/architecture.md` §3, §4, §5 hard
limits, §7) and from the output and configuration contract (`crates/errata-core/src/model.rs`, `config.rs`), never
from the implementation or its output. Each directory is a self-contained scan root:

- a small Python source tree (FastAPI and friends are imported, never installed: nothing here has to be importable);
- optionally `errata.toml` (or `pyproject.toml` with `[tool.errata]`) when the case needs non-default configuration;
- `expected.json`:

```json
{
  "description": "the rule this case pins down, with the spec section",
  "errors": {"NotFound": {"status": 404, "detail": "Not found", "code": null},
             "PaymentFailed": {"status": 402, "detail": null, "detail_hint": "Payment failed"}},
  "functions": {"app.views:get_item": ["NotFound", "400:Invalid input", "400:?"]},
  "absent": ["app.views:helper"]
}
```

- **Error id**: a class error is its class `name` (`Errors.Expired` for a nested class), or `module:name` when the
  bare name is ambiguous within the case; an inline error is `<status>:<detail>`, with `?` for a null detail.
- **`functions`**: each listed key (`<module>:<__qualname__>`) must map to exactly the listed set; `[]` means absent.
- **`absent`**: keys that must not be in the map.
- **`errors`** (optional): the listed fields (`status`, `detail`, `code`, `module`, `name`, `bases`, `detail_hint`) of
  each listed error must equal the map entry; unlisted fields are not checked. JSON `null` means the key is null or
  absent, so `"detail_hint": null` asserts that the entry has no hint (the map omits the key then).
- An empty `functions` with every key in `absent` asserts an empty map (`85_max_files_exceeded`).
- Functions that are not listed are unconstrained. Two files are deliberately invalid and must not be "fixed":
  `05_syntax_error/app/broken_syntax.py` (syntax error) and `06_empty_and_bad_encoding/app/bad_encoding.py`
  (Latin-1 bytes). Every other `.py` file parses as Python 3.13.
- `79_pattern_grammar` contains a non-ASCII identifier (`Überfällig`, NFC) on purpose.
- Directory and module names avoid `tests` and `migrations` unless the case is about the default `exclude`.
  The corpus itself lives under `tests/`: `exclude` matching must be relative to `src`, not to the absolute path.
- ruff skips this directory (`extend-exclude` in `pyproject.toml`): unused imports, redefinitions and unusual
  layouts are part of the input.

## Cases

| Case | Spec | Rule pinned |
|---|---|---|
| `01_module_naming` | 4.1 | module = path relative to `src`, `/`→`.`, `pkg/__init__.py`→`pkg`; directory without `__init__.py` too |
| `02_src_and_include` | 4.1, 7 | `src` + `include` (directory and single file); names start at `src`; files outside are not scanned |
| `03_exclude_defaults` | 4.1, 7 | default `exclude` drops `tests`, `migrations`, `venv`, `node_modules`, `site-packages` dirs at any depth; `testing.py`, `tests.py` stay |
| `04_exclude_custom` | 4.1, 7 | configured `exclude` replaces defaults; `a/b` is a component prefix from `src`; bare names match at any depth |
| `05_syntax_error` | 4.1, 4.4 | a broken file does not stop the scan of healthy ones; `detail or self.DETAIL` gives a null detail with a hint |
| `06_empty_and_bad_encoding` | 4.1 | empty and non-UTF-8 files do not disturb the scan |
| `07_module_level_code` | 4.2 | module-level and class-body raises belong to no function |
| `08_max_file_size` | 4.1, 7 | files over `max-file-size` are skipped; calls into them resolve to nothing |
| `10_qualnames_and_nesting` | 4.2, 4.6 | `<locals>` / nested-class qualnames; implicit call of directly nested functions (not of a local class's methods) |
| `11_duplicate_definitions` | 4.2 | `@overload`, `if`/`else` defs, redefinitions and conditional methods are unioned |
| `12_class_level_assignments` | 4.2, 4.4 | `NAME: T = v` binds; bare `NAME: T` and tuple assignment do not (seen through `self.X` lookups) |
| `20_import_forms` | 4.3 | `import a.b [as c]`, `from a import b [as c]`, dotted calls, function-local imports |
| `21_relative_imports` | 4.3 | `.`, `..`, `...` imports; `.` inside a package `__init__` |
| `22_reexports` | 4.3 | re-exports through `__init__` (renamed, two levels); `from pkg import submodule as alias; alias.f()` |
| `23_submodule_vs_binding` | 4.3 | `from a import b`: binding in `a/__init__` wins, else submodule `a.b` |
| `24_star_imports` | 4.3, 4.4 | chained star imports from scanned modules; unscanned star import binds nothing |
| `25_external_paths` | 4.3, 4.4 | external dotted paths through aliases, module attributes and scanned re-exports |
| `26_scopes_and_aliases` | 4.3 | parameters shadow module names; enclosing-function imports; module-level class alias |
| `27_import_cycles` | 4.3 | cyclic re-export chains resolve to nothing without hanging |
| `30_error_class_hierarchy` | 4.4 | transitive error classes via aliased bases; `bases` nearest first; nested error class qualname |
| `31_attribute_lookup_order` | 4.4 | depth-first left-to-right linearization (diamond differs from C3), mixins; `self.X` names the attribute; status-attrs order when no initializer passes the status |
| `32_status_forms` | 4.4 | every status form, constants in modules and classes, inherited status |
| `33_status_unresolved` | 4.4, 4.5 | unresolvable status (call, external setting, `.value`, unknown `HTTPStatus` name, `WS_` code) is left out; an initializer constant beats an unresolvable attribute |
| `34_detail_forms` | 4.4 | every detail form; f-string, `+`, `.format()` and calls are null |
| `35_code_explicit` | 4.4, 7 | `CODE`/`code` attributes, priority, inheritance, constants; null otherwise |
| `36_code_screaming_snake` | 4.4, 7 | pyhumps-exact codes (`O_AUTH_FAILED`, `PROXY2_FA_REQUIRED`, `LEGACY__ERROR`, …); explicit code wins |
| `37_init_fallback` | 4.4 | initializer chain: the first `__init__` decides what it passes, over attributes on the class and on ancestors; field-wise continuation; chain end; attributes fill what no initializer passes |
| `38_init_chain_arguments` | 4.4 | argument table: constants, `self.X`/`cls.X`/`type(self).X`, parameter defaults, parameters, locals, expressions, positionals, imports inside `__init__`, `<Base>.__init__(self, …)` |
| `39_detail_hint` | 3, 4.4 | `detail_hint` present (reason-appending, `detail or self.DETAIL`, parameter) and absent (constant detail, no attribute, shadowed constant, inline) |
| `40_raise_class_forms` | 4.5, 4.4 | `raise X`, `X()`, `from`, parentheses, conditional and `or` expressions; non-HTTP raises |
| `41_raise_inline` | 4.5 | inline `HTTPException` forms, merging, null detail, omitted detail → reason phrase, dropped dynamic status |
| `42_raise_local_variable` | 4.5 | raising a local variable, flow-insensitively |
| `43_raise_factory_return_annotation` | 4.5 | `raise make_error()` uses the return annotation |
| `44_reraise_forms` | 4.5, 4.7 | bare raise / `raise e` re-raise; swallowing handlers; nested handler re-raising the outer name |
| `45_raising_parameters` | 4.6 | `raise not_found_error()` resolved at call sites: keyword, positional, omitted, methods, keyword-only, instance argument |
| `46_inline_omitted_detail` | 4.5, 7 | omitted detail: reason phrase for FastAPI/Starlette bases; null for custom bases, `detail=None`, unknown status and classes |
| `47_raising_parameter_arguments` | 4.6, 4.7, 4.8 | raising-parameter arguments (class, instance, inline, inline default); guards and pragmas at the call line; pragmas on the callee's raise and def lines |
| `48_type_alias_receivers` | 4.6 | type aliases in annotations: three spellings, imported, re-exported, alias of alias, unions, Optional |
| `49_protocol_receivers` | 4.6 | protocol receivers: full and partial implementations, inherited methods, explicit subclass, `typing_extensions`, `Protocol[T]`, protocol inheritance |
| `50_call_basics` | 4.6 | chains, await, lambdas, comprehensions, f-strings; decorator expressions and defaults ignored |
| `51_class_instantiation` | 4.6 | `C(...)` → `C.__init__` along the bases, in the context of `C` |
| `52_context_classes` | 4.6 | `Base.run` vs `Sub.run` (across modules) when `Sub` overrides `step` |
| `53_super_calls` | 4.6 | `super().m()`, context preserved through it, `super().__init__` |
| `54_classmethods_staticmethods` | 4.6 | `C.m()` in the context of `C`, `cls.m()`, static methods via `self` |
| `55_typed_receivers_annotations` | 4.6 | typed receivers via annotations; subclasses included; untyped receivers resolve to nothing |
| `56_typed_receivers_assignments` | 4.6 | `x = C()`, `with C() as x`, module-level instances, `self.attr` from `__init__`; `x(...)` → `__call__`; `with`/`async with` on typed objects vs `@contextmanager` |
| `57_typed_receivers_return_types` | 4.6, 8 | return annotations, properties, `@cached_property`, `await`, `x = obj.m()`; property access is not a call |
| `58_recursion` | 4.9 | recursion, mutual recursion, cycles with a masked edge |
| `59_call_through` | 4.6 | default call-through helpers vs `add_task` / `run_in_executor` |
| `60_call_through_custom` | 4.6, 7 | configured `call-through` replaces defaults, may name a scanned function |
| `61_try_regions` | 4.7 | body guarded; handler, `else`, `finally`, after-try not |
| `62_nested_try` | 4.7 | nested `try` statements combine; handler bodies guarded only by outer `try`s |
| `63_handler_catch_kinds` | 4.7 | every row of the masking table, tuples, aliases, conditional re-raise |
| `64_contextlib_suppress` | 4.7 | `contextlib.suppress` in all spellings |
| `65_handler_order` | 4.7 | the first matching handler decides, in both directions; three-handler chains; tuples mixing error classes and unrelated exceptions |
| `66_except_star` | 4.7 | `except*` is treated like `except` |
| `67_swallowing_decorator_arguments` | 4.7, 7 | swallowing decorators: bare, `()`, other keywords only, `exception=` class / tuple / unrelated / base class, positional |
| `68_swallowing_decorator_resolution` | 4.7, 7 | decorator resolution: not configured, aliased, module alias, re-export, scanned vs external; stacked; methods; nested |
| `70_ignore_status` | 4.8 | `ignore = ["404", "5xx"]` |
| `71_ignore_class` | 4.8 | `Name`, `mod.Name`, `mod:Name`, `Name+` |
| `72_ignore_code` | 4.8 | code patterns against derived and explicit codes |
| `73_ignore_code_without_style` | 4.4, 4.8 | no derived code without `code-style` |
| `74_ignore_unparseable` | 4.8 | unparseable patterns match nothing |
| `75_pragma_raise_lines` | 4.8 | pragmas on raise lines, multi-line raises, pragma text in strings |
| `76_pragma_call_lines` | 4.8 | pragmas on call lines, multi-line calls |
| `77_pragma_def_lines` | 4.8 | pragmas on `def` lines, decorators, multi-line signatures, context classes, nested defs |
| `78_pragma_patterns` | 4.8 | full pattern grammar inside pragmas |
| `79_pattern_grammar` | 4.8 | every grammar row and invalid input, one pattern per site |
| `80_custom_base_classes` | 4.4, 4.5, 7 | `base-classes` naming a scanned class and another framework; a custom base's inline call without detail is null |
| `81_custom_attrs` | 4.4, 7 | custom `status-attrs` / `detail-attrs` / `code-attrs`; `self.X` ignores them; hint from configured attributes only |
| `82_config_pyproject` | 7 | `[tool.errata]` in `pyproject.toml` |
| `83_config_precedence` | 7 | `errata.toml` wins over `pyproject.toml` entirely |
| `84_config_invalid` | 7, 1 | invalid `errata.toml` → defaults |
| `85_max_files_exceeded` | 5, 7 | more files than `max-files` → `limit`, empty map |
| `86_max_files_at_limit` | 4.1, 5, 7 | exactly `max-files` files → normal; excluded and non-Python files do not count |
| `87_max_files_zero` | 7 | `max-files = 0` disables the cap (`config.rs`) |
| `mini_app` | 4.4–4.9 | realistic service: error hierarchy with codes, `get_one_item`, auth dependency classes, rate limiter, routers; payouts with service-dependency aliases, a `Signer` protocol, a reason-appending error, ordered handlers, a swallowing decorator |
