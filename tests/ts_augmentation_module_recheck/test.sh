#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

cp aug.ts aug.ts.orig
cp other.ts other.ts.orig
cp target.d.ts target.d.ts.orig
cp lib/libmod.js libmod.js.orig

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
cat > dep.ts <<'EOT'
import type {Leaf} from './trans1';
export type Mid = {leaf: boolean};
export const keepNum: number = 1;
EOT
assert_ok "$FLOW" force-recheck dep.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 5. Revert dep.ts ===\n"
cat > dep.ts <<'EOT'
import type {Leaf} from './trans1';
export type Mid = {leaf: Leaf};
export const keepNum: number = 1;
EOT
assert_ok "$FLOW" force-recheck dep.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 6. Cyclic transitive dep edit (cyc_a <-> cyc_b -> aug -> consumer) ===\n"
cat > cyc_a.ts <<'EOT'
import type {CycB} from './cyc_b';
export type CycA = {val: number; next?: CycB};
EOT
assert_ok "$FLOW" force-recheck cyc_a.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 7. Revert cyc_a.ts ===\n"
cat > cyc_a.ts <<'EOT'
import type {CycB} from './cyc_b';
export type CycA = {val: string; next?: CycB};
EOT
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
cat > aug.ts <<'EOT'
import type {CycB} from './cyc_b';
import type {Mid} from './dep';
import type {DtsTag} from './dep_dts';
import type {Event} from './my_event';

declare module './target' {
  interface Widget {
    mid: Mid;
    inlineLeaf: import('./trans2').Leaf;
    cyc: CycB;
    dtsTag: DtsTag;
    customEvent: Event;
    unannotatedMethod();
    addedProp: boolean;
  }
}

declare module 'libmod' {
  interface LibThing {
    mid: Mid;
  }
}

export {};
EOT
assert_ok "$FLOW" force-recheck aug.ts
assert_ok "$FLOW" status --strip-root
assert_errors "$FLOW" check-contents --strip-root consumer.ts <<'EOT'
import {widget} from './target';
export const bad: number = widget.addedProp;
EOT
cp aug.ts.orig aug.ts
assert_ok "$FLOW" force-recheck aug.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 11. Unsaved check-contents adding declare module matches on-disk checking ===\n"
assert_errors "$FLOW" check-contents --strip-root other.ts <<'EOT'
export const x = 1;
declare module './target' {
  const bad: string = 1;
  interface Widget {
    fromOther: Missing;
  }
}
EOT

printf "\n=== 12. Edit the target (reinit) ===\n"
cat > target.d.ts <<'EOT'
import type {Size} from './tdep';

export interface Widget {
  name: string;
  size: Size;
  mid: number;
}

export declare const widget: Widget;
EOT
assert_ok "$FLOW" force-recheck target.d.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 13. Revert target.d.ts ===\n"
cp target.d.ts.orig target.d.ts
assert_ok "$FLOW" force-recheck target.d.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 14. Edit a dependency of the target ===\n"
printf "export type Size = string;\n" > tdep.ts
assert_ok "$FLOW" force-recheck tdep.ts
assert_errors "$FLOW" status --strip-root
printf "export type Size = number;\n" > tdep.ts
assert_ok "$FLOW" force-recheck tdep.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 15. A new file shadows the target, then goes away ===\n"
cat > target.ts <<'EOT'
export interface Widget {
  name: string;
}

export declare const widget: Widget;
EOT
assert_ok "$FLOW" force-recheck target.ts
assert_errors "$FLOW" status --strip-root
rm target.ts
assert_ok "$FLOW" force-recheck target.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 16. A file becomes an augmenting file, then a plain file again ===\n"
cat > other.ts <<'EOT'
import {keepNum} from './dep';

export const fixed: number = keepNum;

declare module './target' {
  interface Widget {
    fromOther: number;
  }
}
EOT
assert_ok "$FLOW" force-recheck other.ts
assert_ok "$FLOW" status --strip-root
assert_errors "$FLOW" check-contents --strip-root consumer.ts <<'EOT'
import {widget} from './target';
export const bad: string = widget.fromOther;
EOT
cp other.ts.orig other.ts
assert_ok "$FLOW" force-recheck other.ts
assert_ok "$FLOW" status --strip-root
assert_errors "$FLOW" check-contents --strip-root consumer.ts <<'EOT'
import {widget} from './target';
export const bad: string = widget.fromOther;
EOT

printf "\n=== 17. Edit the library target (reinit) ===\n"
cat > lib/libmod.js <<'EOT'
declare module 'libmod' {
  declare export interface LibThing {
    id: number;
    mid: string;
  }

  declare export function getLibThing(): LibThing;
}
EOT
assert_ok "$FLOW" force-recheck lib/libmod.js
assert_errors "$FLOW" status --strip-root
cp libmod.js.orig lib/libmod.js
assert_ok "$FLOW" force-recheck lib/libmod.js
assert_ok "$FLOW" status --strip-root

printf "\n=== 18. A package shadows the library target, so the block augments the package, then goes away ===\n"
mkdir -p node_modules/libmod
printf '{"name": "libmod", "types": "index.d.ts"}\n' > node_modules/libmod/package.json
cat > node_modules/libmod/index.d.ts <<'EOT'
export interface LibThing {
  id: string;
}

export declare function getLibThing(): LibThing;
EOT
assert_ok "$FLOW" force-recheck node_modules/libmod/package.json node_modules/libmod/index.d.ts
assert_ok "$FLOW" status --strip-root
assert_errors "$FLOW" check-contents --strip-root consumer.ts <<'EOT'
import {getLibThing} from 'libmod';
export const bad: number = getLibThing().id;
export const ok: string = getLibThing().mid.leaf;
EOT
rm -rf node_modules
assert_ok "$FLOW" force-recheck node_modules/libmod/package.json node_modules/libmod/index.d.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 19. Lazy mode: focus consumer, then transitive dep edit + check-contents ===\n"
assert_ok "$FLOW" stop
start_flow . --lazy
assert_ok "$FLOW" force-recheck --focus consumer.ts
assert_ok "$FLOW" status --strip-root

printf "export type Leaf = number;\n" > trans2.ts
assert_ok "$FLOW" force-recheck trans2.ts
assert_errors "$FLOW" status --strip-root
contents="$(< consumer.ts)"
assert_errors "$FLOW" check-contents --strip-root consumer.ts <<< "$contents"
assert_ok "$FLOW" get-def --strip-root consumer.ts 7 34
printf "export type Leaf = string;\n" > trans2.ts
assert_ok "$FLOW" force-recheck trans2.ts
assert_ok "$FLOW" status --strip-root

printf "\n=== 20. Partial reinit when lib/libmod.js changes and aug.ts is deleted ===\n"
rm aug.ts
cat > lib/libmod.js <<'EOT'
declare module 'libmod' {
  declare export interface LibThing {
    id: number;
    extraLib: number;
  }

  declare export function getLibThing(): LibThing;
}
EOT
assert_ok "$FLOW" force-recheck lib/libmod.js
assert_errors "$FLOW" status --strip-root
