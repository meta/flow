#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

printf "=== 1. Initial check ===\n"
assert_ok "$FLOW" status --strip-root

printf "\n=== 2. Transitive dep edit (trans2 -> trans1 barrel -> dep -> aug -> consumer + inline import) ===\n"
printf "export type Leaf = number;\n" > trans2.ts
assert_ok "$FLOW" force-recheck trans2.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 3. Revert trans2.ts ===\n"
printf "export type Leaf = string;\n" > trans2.ts
assert_ok "$FLOW" force-recheck trans2.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 4. Direct dep edit while consumer also depends on dep via unchanged other.ts ===\n"
cat > dep.ts <<'EOF'
import type {Leaf} from './trans1';
export type Mid = {leaf: boolean};
export const keepNum: number = 1;
EOF
assert_ok "$FLOW" force-recheck dep.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 5. Revert dep.ts ===\n"
cat > dep.ts <<'EOF'
import type {Leaf} from './trans1';
export type Mid = {leaf: Leaf};
export const keepNum: number = 1;
EOF
assert_ok "$FLOW" force-recheck dep.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 6. Cyclic transitive dep edit (cyc_a <-> cyc_b -> aug -> consumer) ===\n"
cat > cyc_a.ts <<'EOF'
import type {CycB} from './cyc_b';
export type CycA = {val: number; next?: CycB};
EOF
assert_ok "$FLOW" force-recheck cyc_a.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 7. Revert cyc_a.ts ===\n"
cat > cyc_a.ts <<'EOF'
import type {CycB} from './cyc_b';
export type CycA = {val: string; next?: CycB};
EOF
assert_ok "$FLOW" force-recheck cyc_a.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 8. External .d.ts dependency edit under incremental_dts=true ===\n"
printf "export type DtsTag = number;\n" > dep_dts.d.ts
assert_ok "$FLOW" force-recheck dep_dts.d.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 9. Revert dep_dts.d.ts ===\n"
printf "export type DtsTag = string;\n" > dep_dts.d.ts
assert_ok "$FLOW" force-recheck dep_dts.d.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 10. Edit aug.ts directly (reinit) ===\n"
cat > aug.ts <<'EOF'
import type {CycB} from './cyc_b';
import type {Mid} from './dep';
import type {DtsTag} from './dep_dts';
import type {Event} from './my_event';

declare global {
  interface MyWin {
    mid: Mid;
    inlineLeaf: import('./trans2').Leaf;
    cyc: CycB;
    dtsTag: DtsTag;
    customEvent: Event;
    unannotatedMethod();
    addedProp: boolean;
  }
  declare enum GlobalNumEnum {
    A = 1,
    B = 2,
  }
}

export {};
EOF
assert_ok "$FLOW" force-recheck aug.ts
assert_ok "$FLOW" status --strip-root
assert_errors "$FLOW" check-contents --strip-root consumer.ts <<'EOF'
export const bad: number = myWin.addedProp;
EOF

printf "\n=== 11. Unsaved check-contents adding declare global matches on-disk checking ===\n"
assert_errors "$FLOW" check-contents --strip-root other.ts <<'EOF'
export const x = 1;
declare global {
  const bad: string = 1;
}
EOF

printf "\n=== 12. Lazy mode: focus consumer, then transitive dep edit + check-contents ===\n"
assert_ok "$FLOW" stop
start_flow . --lazy
assert_ok "$FLOW" force-recheck --focus consumer.ts
assert_ok "$FLOW" status --strip-root

printf "export type Leaf = number;\n" > trans2.ts
assert_ok "$FLOW" force-recheck trans2.ts
assert_errors "$FLOW" status --strip-root
assert_errors "$FLOW" check-contents --strip-root consumer.ts < consumer.ts
assert_ok "$FLOW" get-def --strip-root consumer.ts 11 37

printf "\n=== 13. Partial reinit when lib/globals.d.ts changes and aug.ts is deleted ===\n"
rm aug.ts
cat > lib/globals.d.ts <<'EOF'
interface MyWin {
  title: string;
  extraLib: number;
}
declare const myWin: MyWin;
EOF
assert_ok "$FLOW" force-recheck lib/globals.d.ts
assert_errors "$FLOW" status --strip-root
