#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

set -euo pipefail
set +x # don't print the secrets!

TAG="${RELEASE_TAG:-${GITHUB_REF_NAME:-}}"
if [[ ! "$TAG" =~ ^v[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z]+([.-][0-9A-Za-z]+)*)?$ ]]; then
  echo "Error: invalid or missing release tag: '${TAG}'" >&2
  exit 1
fi

VERSION="${TAG#v}"
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="${REPO_ROOT:-$(cd "$SCRIPT_DIR/.." && pwd)}"

pushd "$REPO_ROOT/packages/flow-bin"
make publish VERSION="$VERSION" PUBLISH_SCRIPT="$SCRIPT_DIR/publish_npm_package.sh"
popd > /dev/null
