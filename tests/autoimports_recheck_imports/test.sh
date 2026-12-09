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

printf "\nDrop the only import of qqDropped, add the module waiter.js imports, and stop exporting qqRemoved, which keeper.js still imports:\n"
printf '// @flow\n' > dropper.js
printf '// @noflow\nexport const qqResolved = 1;\n' > later.js
printf '// @flow\nexport const qqKept = 1;\n' > lib.js
assert_ok "$FLOW" force-recheck --no-auto-start dropper.js later.js lib.js
assert_errors "$FLOW" status --no-auto-start --strip-root .
auto_imports

printf "\nDone!\n"
