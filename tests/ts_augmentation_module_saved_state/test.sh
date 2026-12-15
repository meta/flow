#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

printf "=== 1. Generate saved states A and B ===\n"
cp lib/libmod.js libmod.js.orig
cp trans.ts trans.ts.orig
cp consumer.ts consumer.ts.orig
cp target.d.ts target.d.ts.orig
cp tdep.ts tdep.ts.orig
assert_ok "$FLOW" status --strip-root
assert_ok "$FLOW" save-state --root . --out .flow.saved_state_A > /dev/null
assert_ok "$FLOW" stop

printf "\n// state B\n" >> lib/libmod.js
start_flow . --saved-state-fetcher none
assert_ok "$FLOW" save-state --root . --out .flow.saved_state_B > /dev/null
assert_ok "$FLOW" stop

cp libmod.js.orig lib/libmod.js
cp .flow.saved_state_A .flow.saved_state

printf "\n=== 2. Same-root saved state (lazy) + transitive dep edit after load ===\n"
: > .flow.saved_state_file_changes
start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
assert_ok "$FLOW" status --strip-root

printf "export type Leaf = number;\n" > trans.ts
assert_ok "$FLOW" force-recheck --no-auto-start trans.ts
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop
cp trans.ts.orig trans.ts

printf "\n=== 3. Saved state with transitive dep changed BEFORE load (non-lazy & lazy) ===\n"
printf "export type Leaf = number;\n" > trans.ts
printf "%s/trans.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --saved-state-fetcher local --saved-state-no-fallback
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop

start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop

cp trans.ts.orig trans.ts

printf "\n=== 4. Saved state where ONLY consumer.ts changed before load (non-lazy & lazy --saved-state-force-recheck) ===\n"
cat > consumer.ts <<'EOT'
import {widget} from './target';
export const s: number = widget.mid.leaf;
EOT
printf "%s/consumer.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --saved-state-fetcher local --saved-state-no-fallback
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop

start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback --saved-state-force-recheck
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop
cp consumer.ts.orig consumer.ts

printf "\n=== 5. Saved state with the target or a dependency of the target changed BEFORE load (non-lazy & lazy) ===\n"
cat > target.d.ts <<'EOT'
import type {Size} from './tdep';

export interface Widget {
  size: Size;
  mid: number;
}

export declare const widget: Widget;
EOT
printf "%s/target.d.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --saved-state-fetcher local --saved-state-no-fallback
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop
cp target.d.ts.orig target.d.ts

printf "export type Size = string;\n" > tdep.ts
printf "%s/tdep.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop
cp tdep.ts.orig tdep.ts

printf "\n=== 6. Saved-state reinit on libdef + mergebase change preserves aug.ts and the target in checked_files ===\n"
: > .flow.saved_state_file_changes
start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
printf "\n// state B\n" >> lib/libmod.js
cp .flow.saved_state_B .flow.saved_state
: > .flow.saved_state_file_changes
assert_ok "$FLOW" force-recheck --no-auto-start lib/libmod.js --changed-mergebase --missed-changes
assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
assert_ok "$FLOW" status --strip-root
printf "export type Leaf = number;\n" > trans.ts
assert_ok "$FLOW" force-recheck --no-auto-start trans.ts
assert_errors "$FLOW" status --strip-root
printf "export type Size = string;\n" > tdep.ts
assert_ok "$FLOW" force-recheck --no-auto-start tdep.ts
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop
cp libmod.js.orig lib/libmod.js
cp trans.ts.orig trans.ts
cp tdep.ts.orig tdep.ts
cp .flow.saved_state_A .flow.saved_state

printf "\n=== 7. Different-root saved state (lazy) + transitive dep invalidation ===\n"
mkdir -p new_root/lib
cp .flowconfig new_root/
cp lib/libmod.js new_root/lib/
cp trans.ts dep.ts aug.ts consumer.ts target.d.ts tdep.ts new_root/
cp .flow.saved_state new_root/.flow.saved_state
: > new_root/.flow.saved_state_file_changes

(
  cd new_root || exit 1
  start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
  assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
  assert_ok "$FLOW" status --strip-root

  printf "export type Leaf = number;\n" > trans.ts
  assert_ok "$FLOW" force-recheck --no-auto-start trans.ts
  assert_errors "$FLOW" status --strip-root
  assert_ok "$FLOW" stop

  printf "\n=== 8. Different-root saved state rejects aug.ts change (no-fallback) & falls back cleanly ===\n"
  cp ../trans.ts.orig trans.ts
  cat > aug.ts <<'EOT'
import type {Mid} from './dep';
declare module './target' {
  interface Widget {
    mid: Mid;
    extraNum: number;
  }
}
declare module 'libmod' {
  interface LibThing {
    mid: Mid;
  }
}
export {};
EOT
  printf "%s/aug.ts\n" "$(pwd)" > .flow.saved_state_file_changes
  assert_exit 78 start_flow_unsafe . --lazy --saved-state-fetcher local --saved-state-no-fallback

  start_flow . --saved-state-fetcher local
  assert_ok "$FLOW" status --strip-root
  assert_errors "$FLOW" check-contents --strip-root consumer.ts <<'EOT'
import {widget} from './target';
export const bad: string = widget.extraNum;
EOT
  assert_ok "$FLOW" stop
)
