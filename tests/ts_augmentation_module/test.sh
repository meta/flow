#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

printf "=== 1. Initial check ===\n"
assert_errors "$FLOW" status --strip-root

printf "\n=== 2. Edit a dependency of the augmenting file ===\n"
printf "export type Color = number;\n" > dep.ts
assert_ok "$FLOW" force-recheck dep.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 3. Revert dep.ts ===\n"
printf "export type Color = 'red' | 'blue';\n" > dep.ts
assert_ok "$FLOW" force-recheck dep.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 4. Edit the augmenting file ===\n"
cp aug.ts aug.ts.orig
cat > aug.ts <<'EOS'
declare module 'libmod' {
  interface LibThing {
    color: string;
  }
}

export {};
EOS
assert_ok "$FLOW" force-recheck aug.ts
assert_errors "$FLOW" status --strip-root
cp aug.ts.orig aug.ts
assert_ok "$FLOW" force-recheck aug.ts

printf "\n=== 5. Lazy saved state: focus consumer.ts, then edit a dependency of the augmenting file ===\n"
assert_ok "$FLOW" save-state --root . --out .flow.saved_state > /dev/null
assert_ok "$FLOW" stop
: > .flow.saved_state_file_changes
start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
assert_errors "$FLOW" status --strip-root
printf "export type Color = number;\n" > dep.ts
assert_ok "$FLOW" force-recheck --no-auto-start dep.ts
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop

printf "\n=== 6. Saved state with a dependency of the augmenting file changed before load ===\n"
printf "%s/dep.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --saved-state-fetcher local --saved-state-no-fallback
assert_errors "$FLOW" status --strip-root
