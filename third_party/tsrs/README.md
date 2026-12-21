# Vendored `tsrs` Checker Crates

This directory vendors the minimal `tsrs_checker` subset of [`oxc-project/tsrs`](https://github.com/oxc-project/tsrs) (Apache-2.0; see [`LICENSE`](./LICENSE) and [`NOTICE`](./NOTICE)).

## Upstream Version & Resync

- **Upstream repository:** https://github.com/oxc-project/tsrs
- **Vendored commit:** [`f1069c369e3a539ed78a2ca5ede038407ba04c6e`](https://github.com/oxc-project/tsrs/commit/f1069c369e3a539ed78a2ca5ede038407ba04c6e) (`2026-12-11`)
- **Latest preceding upstream release tag:** [`v7.1.0-rc.3`](https://github.com/oxc-project/tsrs/releases/tag/v7.1.0-rc.3) (`f69327ae904d030a1861d3855c8f2a0044b238eb`)
- **Resync diff against upstream `main`:** https://github.com/oxc-project/tsrs/compare/f1069c369e3a539ed78a2ca5ede038407ba04c6e...main

## Scope

Only the 15 crates in `tsrs_checker`'s transitive dependency closure are vendored under `crates/`:

`tsrs_core`, `tsrs_diagnostics`, `tsrs_spanmap`, `tsrs_ast`, `tsrs_scanner`, `tsrs_binder`, `tsrs_vfs`, `tsrs_module`, `tsrs_tsoptions`, `tsrs_pseudochecker`, `tsrs_modulespecifiers`, `tsrs_sourcemap`, `tsrs_printer`, `tsrs_astnav`, `tsrs_checker`.

`tsrs_parser`, `tsrs_compiler`, `tsrs_cli`, `tsrs_lsp`, `tsrs_transformers`, `tsrs_declarations`, and `tsrs_vfs`'s embedded `.d.ts` libraries are intentionally omitted so Flow always owns parsing, `type_sig`, and builtins (`tslib`).

## Local Adaptations to Preserve on Resync

1. **`tsrs_vfs`**: keep `features = ["noembed"]` with empty `EMBEDDED_CONTENTS` and pure-Rust `osvfs/os.rs` without `windows_sys`.
2. **Third-party crates**: replace `dragonbox_ecma` with `ryu`, `unicode_id_start` with `unicode_ident`, and `smallbitvec` with `Vec<bool>`.
3. **`tsrs_parser` decoupling**: keep the two `tsrs_parser` call sites in `tsrs_tsoptions` / `tsrs_checker` stubbed out.
4. **Workspace sync**: run `arc autocargo` after updating `BUCK` files and update the commit hash and compare link above.
