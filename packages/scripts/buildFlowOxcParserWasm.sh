#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

set -e -o pipefail

if [[ $# -ne 1 ]]; then
  echo "Usage: $0 OUTPUT_PATH" >&2
  exit 2
fi

THIS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FLOW_DIR="$(realpath "$THIS_DIR/.."/..)"
REPO_DIR="$(realpath "$FLOW_DIR/../..")"
OUTPUT="$1"

INTERNAL_RUST_BIN="$REPO_DIR/third-party/rust-toolchain/rustup/current/basic/bin"
if [[ -d "$INTERNAL_RUST_BIN" ]]; then
  export PATH="$INTERNAL_RUST_BIN:$PATH"
fi

export RUSTC_BOOTSTRAP="${RUSTC_BOOTSTRAP:-1}"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$FLOW_DIR/target}"

CARGO_CONFIG="$REPO_DIR/third-party/rust/.cargo/config.toml"
CARGO_ARGS=(
  --manifest-path "$FLOW_DIR/Cargo.toml"
  --package flow_oxc_parser_wasm
  --target wasm32-unknown-unknown
  --release
  --lib
  --crate-type cdylib
  --config 'profile.release.opt-level=3'
  --config 'profile.release.lto="fat"'
  --config 'profile.release.codegen-units=1'
  --config 'target.wasm32-unknown-unknown.rustflags=["-Cpanic=abort","-Clink-arg=-zstack-size=4194304"]'
)
if [[ -f "$CARGO_CONFIG" ]]; then
  CARGO_ARGS+=(--config "$CARGO_CONFIG" --offline --locked)
fi

"${CARGO:-cargo}" rustc "${CARGO_ARGS[@]}"

RAW_WASM="$CARGO_TARGET_DIR/wasm32-unknown-unknown/release/flow_oxc_parser_wasm.wasm"
if [[ ! -f "$RAW_WASM" ]]; then
  echo "Expected WASM cdylib was not produced: $RAW_WASM" >&2
  exit 1
fi

mkdir -p "$(dirname "$OUTPUT")"
rm -f "$OUTPUT"

if command -v "${WASM_OPT:-wasm-opt}" >/dev/null 2>&1; then
  "${WASM_OPT:-wasm-opt}" -O3 --detect-features --strip-debug --strip-producers "$RAW_WASM" -o "$OUTPUT"
else
  cp "$RAW_WASM" "$OUTPUT"
fi

echo "Built $OUTPUT"
