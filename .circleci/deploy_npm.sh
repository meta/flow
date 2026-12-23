#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

set -euo pipefail

TAG="${RELEASE_TAG:-${GITHUB_REF_NAME:-}}"
if [[ ! "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$ ]]; then
  echo "Error: invalid or missing release tag: '${TAG}'" >&2
  exit 1
fi

SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
PUBLISH="$SCRIPT_DIR/publish_npm_package.sh"

"$PUBLISH" ./dist/npm-flow-estree.tgz
"$PUBLISH" ./dist/npm-flow-parser.tgz
"$PUBLISH" ./dist/npm-flow-eslint.tgz
"$PUBLISH" ./dist/npm-flow-transform.tgz

# Depends on the four packages above at exact versions, so it goes after them.
"$PUBLISH" ./dist/npm-flow-api-translator.tgz

"$PUBLISH" ./dist/npm-flow-remove-types.tgz
"$PUBLISH" ./dist/npm-flow-node.tgz
"$PUBLISH" ./dist/npm-flow-upgrade.tgz
