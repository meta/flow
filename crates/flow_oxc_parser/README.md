# Forked Oxc Parser Crates (`flow_oxc_*`)

This set of crates forks the minimal `oxc_parser` transitive dependency closure of [`oxc-project/oxc`](https://github.com/oxc-project/oxc) (MIT licensed; see [`LICENSE`](./LICENSE)) with Flow's native parser extensions from D139558297.

## Upstream Version

- **Upstream repository:** https://github.com/oxc-project/oxc
- **Vendored version:** `0.164.0`
- **Vendored commit:** [`949033f39bff1314a434fd988df05c039f16fd1a`](https://github.com/oxc-project/oxc/commit/949033f39bff1314a434fd988df05c039f16fd1a)

## Scope

The 13 forked crates under `fbcode/flow/crates/` are:

- `flow_oxc_allocator`
- `flow_oxc_ast`
- `flow_oxc_ast_macros`
- `flow_oxc_ast_visit`
- `flow_oxc_data_structures`
- `flow_oxc_diagnostics`
- `flow_oxc_ecmascript`
- `flow_oxc_estree`
- `flow_oxc_parser`
- `flow_oxc_regular_expression`
- `flow_oxc_span`
- `flow_oxc_str`
- `flow_oxc_syntax`

All other Oxc crates (`oxc_semantic`, `oxc_linter`, `oxc_formatter`, `oxc_codegen`, `oxc_transformer`, `oxc_minifier`, etc.) are omitted. `oxc_index` is used directly from `fbsource//third-party/rust:oxc_index`.

## Local Adaptations

1. **Crate prefix:** The 13 forked crates are prefixed with `flow_` (`flow_oxc_*`) to avoid colliding with `fbsource//third-party/rust:oxc_*`.
2. **Generated AST code:** `src/generated/*.rs` files in `flow_oxc_ast`, `flow_oxc_ast_macros`, `flow_oxc_ast_visit`, and `flow_oxc_parser` are regenerated with `oxc_ast_tools` for the Flow AST nodes and checked in directly.
3. **Third-party crates:** `nonmax` is imported via `oxc_index::nonmax`; `unicode-id-start` is replaced with `unicode-ident` plus the 23/19-codepoint ECMA `ID_Start`/`ID_Continue` delta; `zmij_ecma` is replaced with `zmij` plus ECMA-262 `Number::toString` formatting in `flow_oxc_syntax::number::ToJsString`.
4. **Examples / integration tests:** Upstream `examples/` and `tests/` (which depend on `pico-args`, `insta`, and `quickcheck`) are omitted, and the `#![doc = include_str!("../examples/...")]` directives are removed from `flow_oxc_parser/src/lib.rs`.
5. **Workspace sync:** `Cargo.toml` files and `fbcode/flow/Cargo.lock` are generated from `BUCK` via `arc autocargo fbcode/flow`.
