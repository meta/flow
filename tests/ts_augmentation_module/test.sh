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
printf "export type Color = 'red' | 'blue';\n" > dep.ts
assert_ok "$FLOW" force-recheck dep.ts

printf "\n=== 3. Edit the augmenting file ===\n"
cp aug.ts aug.ts.orig
cat > aug.ts <<'EOS'
declare module 'libmod' {
  interface LibThing {
    color: string;
  }
}

declare module './target' {
  interface Widget {
    color: string;
  }
}

export {};
EOS
assert_ok "$FLOW" force-recheck aug.ts
assert_errors "$FLOW" status --strip-root
cp aug.ts.orig aug.ts
assert_ok "$FLOW" force-recheck aug.ts

printf "\n=== 4. Edit the target ===\n"
cp target.d.ts target.d.ts.orig
cat > target.d.ts <<'EOS'
export declare class Widget {
  name: number;
}

export interface Options {
  size: number;
}

export declare function make(options: Options): Widget;
EOS
assert_ok "$FLOW" force-recheck target.d.ts
assert_errors "$FLOW" status --strip-root
cp target.d.ts.orig target.d.ts
assert_ok "$FLOW" force-recheck target.d.ts

printf "\n=== 5. Edit a dependency of the target ===\n"
printf "export type Size = string;\n" > tdep.ts
assert_ok "$FLOW" force-recheck tdep.ts
assert_errors "$FLOW" status --strip-root
printf "export type Size = number;\n" > tdep.ts
assert_ok "$FLOW" force-recheck tdep.ts

printf "\n=== 6. A new file shadows the target, then goes away ===\n"
cat > target.ts <<'EOS'
export declare class Widget {
  name: boolean;
}

export interface Options {
  size: number;
}

export declare function make(options: Options): Widget;
EOS
assert_ok "$FLOW" force-recheck target.ts
assert_errors "$FLOW" status --strip-root
rm target.ts
assert_ok "$FLOW" force-recheck target.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 7. A file becomes an augmenting file, then a plain file again ===\n"
cat > other.ts <<'EOS'
import {make} from './target';
export const viaOther: string = make({size: 1}).viaOther;
declare module './target' {
  interface Widget {
    viaOther: number;
  }
}
EOS
assert_ok "$FLOW" force-recheck other.ts
assert_errors "$FLOW" status --strip-root
cat > other.ts <<'EOS'
export {};
EOS
assert_ok "$FLOW" force-recheck other.ts
assert_errors "$FLOW" status --strip-root

printf "\n=== 8. check-contents of an importer and of the augmenting file ===\n"
consumer_contents=$(cat consumer.ts)
aug_contents=$(cat aug.ts)
assert_errors "$FLOW" check-contents --strip-root consumer.ts <<< "$consumer_contents"
assert_errors "$FLOW" check-contents --strip-root aug.ts <<< "$aug_contents"

printf "\n=== 9. Lazy saved state: focus consumer.ts, then edit a dependency of the target and of the augmenting file ===\n"
assert_ok "$FLOW" save-state --root . --out .flow.saved_state > /dev/null
assert_ok "$FLOW" stop
: > .flow.saved_state_file_changes
start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
assert_errors "$FLOW" status --strip-root
printf "export type Size = string;\n" > tdep.ts
assert_ok "$FLOW" force-recheck --no-auto-start tdep.ts
assert_errors "$FLOW" status --strip-root
printf "export type Size = number;\n" > tdep.ts
assert_ok "$FLOW" force-recheck --no-auto-start tdep.ts
printf "export type Color = number;\n" > dep.ts
assert_ok "$FLOW" force-recheck --no-auto-start dep.ts
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop

printf "\n=== 10. Saved state with a dependency of the augmenting file changed before load ===\n"
printf "%s/dep.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --saved-state-fetcher local --saved-state-no-fallback
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop
printf "export type Color = 'red' | 'blue';\n" > dep.ts

printf "\n=== 11. Saved state with the target changed before load ===\n"
cat > target.d.ts <<'EOS'
export declare class Widget {
  name: number;
}

export interface Options {
  size: number;
}

export declare function make(options: Options): Widget;
EOS
printf "%s/target.d.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --saved-state-fetcher local --saved-state-no-fallback
assert_errors "$FLOW" status --strip-root
assert_ok "$FLOW" stop
cp target.d.ts.orig target.d.ts

printf "\n=== 12. Lazy saved state with a dependency of the target changed before load ===\n"
printf "export type Size = string;\n" > tdep.ts
printf "%s/tdep.ts\n" "$(pwd)" > .flow.saved_state_file_changes
start_flow . --lazy --saved-state-fetcher local --saved-state-no-fallback
assert_ok "$FLOW" force-recheck --focus --no-auto-start consumer.ts
assert_errors "$FLOW" status --strip-root
