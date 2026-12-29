#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# The only spread is under the opaque. It must disappear with the flag, leaving
# the optional field of the operand and the required field of the slice.
for layout in --dedup --graph; do
  assert_ok "$FLOW" dump-types --for-tool "$layout" --json --json-direct spread.js > dump.json
  [[ $(<dump.json) == *'"kind":"SpreadType"'* ]]
  assert_ok "$FLOW" dump-types --for-tool "$layout" --json --json-direct --evaluate-type-destructors spread.js > dump.json
  dump=$(<dump.json)
  [[ $dump != *'"kind":"SpreadType"'* ]]
  [[ $dump == *'"x":{"kind":"Field","optional":true'*'"y":{"kind":"Field","optional":false'* ]]
  echo "$layout: evaluated spread"
done

# Each use of Wrap shares the spread location, but consumes a different operand.
# Nor should expanding the left occurrence stop the right one.
for layout in '--for-tool --graph' '--for-tool 20 --dedup'; do
  read -r -a flags <<< "$layout"
  assert_ok "$FLOW" dump-types "${flags[@]}" --json --json-direct --evaluate-type-destructors nested.js > dump.json
  dump=$(<dump.json)
  [[ $dump != *'"kind":"SpreadType"'* ]]
  [[ $dump == *'"a":{"kind":"Field"'* ]]
done
echo 'evaluated nested spread'

# Each expansion instantiates the same spread with a larger argument and a fresh id.
assert_ok "$FLOW" dump-types --for-tool --graph --graph-node-cap 10000 --json --json-direct --evaluate-type-destructors growing.js > dump.json
[[ $(<dump.json) == *'"kind":"SpreadType"'* ]]
# Dump only the use, so a spread from the declaration cannot satisfy the test.
assert_ok "$FLOW" dump-types --for-tool 20 --dedup --json --json-direct --evaluate-type-destructors recur.js > dump.json
[[ $(<dump.json) == *'"kind":"SpreadType"'* ]]
echo 'kept recursive spread'
