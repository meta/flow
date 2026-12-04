#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# Save original package.json
cp node_modules/pkg/package.json node_modules/pkg/package.json.orig

printf "\nState 1: types -> a.d.ts (x is number)\n"
assert_errors "$FLOW" status --no-auto-start .

printf "\nState 2: types -> b.d.ts (x is string)\n"
cp tmp/package.json node_modules/pkg/package.json
assert_ok "$FLOW" force-recheck --no-auto-start node_modules/pkg/package.json

assert_errors "$FLOW" status --no-auto-start .

# Restore original
mv node_modules/pkg/package.json.orig node_modules/pkg/package.json
