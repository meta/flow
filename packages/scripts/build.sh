#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

set -xe -o pipefail

THIS_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
FLOW_PARSER_SRC_DIR="$THIS_DIR/../flow-parser/oxidized-src"
BOOTSTRAP_DIR="$THIS_DIR/bootstrap"

PACKAGES=(
  flow-estree
  flow-parser
  flow-eslint
  flow-transform
  flow-api-translator
)

BOOTSTRAP_PACKAGES=(
  flow-estree
  flow-parser
)

# The parser override in babel.config.js requires the workspace plugin to be
# built. Disable it for the bootstrap pass below; we unset just before the final
# pass when the chain is ready.
export SKIP_FLOW_PARSER_OVERRIDE=1

# Yarn install all packages
yarn install --offline
yarn --cwd "$BOOTSTRAP_DIR" install --frozen-lockfile --offline

# Generate Flow transform builders from the checked-in Flow ESTree schema.
yarn babel-node "$THIS_DIR/transform/genTransformNodeTypes.js"

# Use internal FB build or pass path to WASM parser as first command line argument
FB_BUILD_WASM_PARSER="$THIS_DIR/facebook/buildFlowWasmParser.sh"
if [[ -f "${1:-}" ]]; then
  WASM_PARSER="$1"
elif [[ -f "$FB_BUILD_WASM_PARSER" ]]; then
  WASM_PARSER=$("$FB_BUILD_WASM_PARSER")
else
  echo "Failed to get WASM parser" 1>&2
  exit 1
fi

FB_BUILD_OXC_WASM_PARSER="$THIS_DIR/facebook/buildFlowOxcWasmParser.sh"
OSS_BUILD_OXC_WASM_PARSER="$THIS_DIR/buildFlowOxcParserWasm.sh"
if [[ -n "${2:-}" ]]; then
  if [[ ! -f "$2" ]]; then
    echo "OXC WASM parser path does not exist: $2" 1>&2
    exit 1
  fi
  OXC_WASM_PARSER="$2"
elif [[ -n "${FLOW_OXC_PARSER_WASM_PATH:-}" ]]; then
  if [[ ! -f "$FLOW_OXC_PARSER_WASM_PATH" ]]; then
    echo "FLOW_OXC_PARSER_WASM_PATH does not exist: $FLOW_OXC_PARSER_WASM_PATH" 1>&2
    exit 1
  fi
  OXC_WASM_PARSER="$FLOW_OXC_PARSER_WASM_PATH"
elif [[ -f "$FB_BUILD_OXC_WASM_PARSER" ]]; then
  OXC_WASM_PARSER=$("$FB_BUILD_OXC_WASM_PARSER")
elif [[ -f "$OSS_BUILD_OXC_WASM_PARSER" ]]; then
  OXC_WASM_PARSER="$THIS_DIR/../flow-parser/dist/flow_oxc_parser.wasm"
  "$OSS_BUILD_OXC_WASM_PARSER" "$OXC_WASM_PARSER"
else
  echo "Failed to get Oxc WASM parser" 1>&2
  exit 1
fi

package_src_dir() {
  local package="$1"
  if [[ "$package" == "flow-parser" ]]; then
    echo "$FLOW_PARSER_SRC_DIR"
  else
    echo "$THIS_DIR/../$package/src"
  fi
}

package_dist_dir() {
  local package="$1"
  echo "$THIS_DIR/../$package/dist"
}

# Create fresh dist directory for each package, and copy source files in
for package in "${PACKAGES[@]}"; do
  DIST_DIR="$(package_dist_dir "$package")"
  SRC_DIR="$(package_src_dir "$package")"

  if [[ ! -d "$SRC_DIR" ]]; then
    continue
  fi

  # Clean dist
  rm -rf "$DIST_DIR"
  cp -r "$SRC_DIR" "$DIST_DIR"

  # There is no system for flow to emit flow declarations for files
  # So we rename all the JS files to .js.flow so they are treated like flow declarations
  find "$DIST_DIR" -type f -name "*.js" | while read -r file; do
    # Check if file contains flow annotation
    if grep -q " @flow" "$file"; then
      # Create a new file with .js.flow extension
      new_file="${file}.flow"
      # Only proceed if the destination doesn't already exist
      if [ ! -f "$new_file" ]; then
        cp "$file" "$new_file"
      fi
    fi
  done

  # Copy just the JS files again
  if [[ "$package" == "flow-parser" ]]; then
    rsync -a --include="*/" --include="*.js" --exclude="*" "$SRC_DIR/" "$DIST_DIR/"
  else
    rsync -a --include="*/" --include="*.js" --exclude="*" "$SRC_DIR" "$DIST_DIR"
  fi
done

# Replace flow-estree's source-only selector declaration with the complete
# declaration shipped to package consumers.
yarn babel-node "$THIS_DIR/genSelectorTypes.js"

for generator in \
  genTransformCloneTypes.js \
  genTransformModifyTypes.js \
  genTransformReplaceNodeTypes.js; do
  yarn babel-node "$THIS_DIR/transform/$generator"
done

# Generate source code that only applies to dist directory
node "$THIS_DIR/genFlowWasmParser.js" "$WASM_PARSER"

# Bootstrap pass: strip Flow from the parser-plugin chain first, with the
# parser override still disabled (SKIP_FLOW_PARSER_OVERRIDE is set above).
# After this loop their dist/index.js files are valid plain JS, so the
# override can be re-enabled for the remaining packages.
#
# `flow-remove-types` runs ahead of Babel here because stock `@babel/parser`
# does not understand every Flow syntax form these sources use (`readonly`
# variance, `as` casts). Stripping first keeps the bootstrap free of any
# dependency on the not-yet-built parser plugin.
for package in "${BOOTSTRAP_PACKAGES[@]}"; do
  PACKAGE_DIST_DIR="$(package_dist_dir "$package")"
  if [[ ! -d "$PACKAGE_DIST_DIR" ]]; then
    continue
  fi
  find "$PACKAGE_DIST_DIR" -type f -name "*.js" | while read -r file; do
    yarn --cwd "$BOOTSTRAP_DIR" flow-remove-types --quiet --pretty --remove-empty-imports \
      --out-file "$file.stripped" \
      "$file"
    mv "$file.stripped" "$file"
  done
  BABEL_IGNORE_ARGS=()
  if [[ "$package" == "flow-parser" ]]; then
    BABEL_IGNORE_ARGS=(
      --ignore
      "$PACKAGE_DIST_DIR/transform/print/**"
    )
  fi
  yarn babel \
    --config-file="$THIS_DIR/../babel.config.js" \
    "$PACKAGE_DIST_DIR" \
    --out-dir="$PACKAGE_DIST_DIR" \
    "${BABEL_IGNORE_ARGS[@]}"
done

# Re-enable the override so the remaining packages can be parsed with
# flow-parser (they contain Flow `as` cast syntax).
unset SKIP_FLOW_PARSER_OVERRIDE

for package in "${PACKAGES[@]}"; do
  # Skip packages already processed in the bootstrap pass above.
  case " ${BOOTSTRAP_PACKAGES[*]} " in
    *" $package "*)
      if [[ "$package" != "flow-parser" ]]; then
        continue
      fi
      ;;
  esac
  PACKAGE_DIST_DIR="$(package_dist_dir "$package")"
  if [[ ! -d "$PACKAGE_DIST_DIR" ]]; then
    continue
  fi
  yarn babel --config-file="$THIS_DIR/../babel.config.js" "$PACKAGE_DIST_DIR" --out-dir="$PACKAGE_DIST_DIR"
done

# Compile the TypeScript `flow-parser/oxc-based` runtime, emit `.d.ts` typings,
# and drop `flow_oxc_parser.wasm` into `flow-parser/dist/` after Babel finishes
# so `flow-remove-types` / Babel do not reprocess the generated TS/JS outputs.
node "$THIS_DIR/../node_modules/typescript/bin/tsc" -p "$THIS_DIR/../flow-parser/oxc-based-src/tsconfig.json"
mkdir -p "$THIS_DIR/../flow-parser/dist/oxc-based/generated"
cp "$THIS_DIR/../flow-parser/oxc-based-src/generated/"*.js \
   "$THIS_DIR/../flow-parser/oxc-based-src/generated/"*.d.ts \
   "$THIS_DIR/../flow-parser/dist/oxc-based/generated/"
OXC_WASM_DEST="$THIS_DIR/../flow-parser/dist/flow_oxc_parser.wasm"
if [[ "$OXC_WASM_PARSER" != "$OXC_WASM_DEST" ]]; then
  cp "$OXC_WASM_PARSER" "$OXC_WASM_DEST"
fi

# Validate that the generated flow files are sane
# We don't bother validating the raw-js files as they are validated by babel first
yarn eslint \
  "*/dist/**/*.js.flow" \
  --no-ignore
