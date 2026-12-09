#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

auto_imports() {
  assert_ok "$FLOW" autocomplete --imports --strip-root --wait-for-recheck true \
    query.js 2 3 < query.js.txt
}

printf "Auto-imports at startup:\n"
auto_imports

printf "\nRename an export, delete a file, make a file untyped, and rename a re-exported export:\n"
printf '// @flow\nexport const qqAfter = 1;\n' > modified.js
rm deleted.js
printf '// @noflow\nexport const qqUntyped = 1;\n' > untyped.js
printf '// @flow\nexport const qqStarredAfter = 1;\n' > starred.js
assert_ok "$FLOW" force-recheck --no-auto-start modified.js deleted.js untyped.js starred.js
assert_ok "$FLOW" status --no-auto-start --strip-root .
auto_imports

printf "\nDone!\n"
