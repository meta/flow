#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

reinit_count() {
  awk 'index($0, "Will require full check reinit") { count++ } END { print count + 0 }' "$FLOW_LOG_FILE"
}

assert_reinit_since() {
  if [ "$1" -ge "$(reinit_count)" ]; then
    echo "expected full reinit"
    exit 1
  fi
}

assert_no_reinit_since() {
  if [ "$1" -ne "$(reinit_count)" ]; then
    echo "unexpected full reinit"
    exit 1
  fi
}

printf "======initial state======\n"
assert_errors "$FLOW" status .

printf "\n\n======adding an external .d.ts stays incremental======\n"
before=$(reinit_count)
echo "export declare const standalone: number;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======adding a .d.ts shadowing a relative .js stays incremental======\n"
before=$(reinit_count)
echo "export declare const val: number;" > dep.d.ts
assert_ok "$FLOW" force-recheck dep.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======adding a .d.ts shadowing a Haste .js stays incremental======\n"
before=$(reinit_count)
echo "export declare const hasteVal: number;" > HasteDep.d.ts
assert_ok "$FLOW" force-recheck HasteDep.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======editing an external .d.ts stays incremental======\n"
before=$(reinit_count)
echo "export declare const standalone: string;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======breaking an external .d.ts stays incremental======\n"
before=$(reinit_count)
echo "export declare const standalone = ;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======fixing an invalid .d.ts into external stays incremental======\n"
before=$(reinit_count)
echo "export declare const standalone: number;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======deleting external .d.ts files stays incremental======\n"
before=$(reinit_count)
rm dep.d.ts HasteDep.d.ts
assert_ok "$FLOW" force-recheck dep.d.ts HasteDep.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======adding and deleting an external .d.mts stays incremental======\n"
before=$(reinit_count)
echo "export {};" > external.d.mts
assert_ok "$FLOW" force-recheck external.d.mts
assert_errors "$FLOW" status . > /dev/null
rm external.d.mts
assert_ok "$FLOW" force-recheck external.d.mts
assert_errors "$FLOW" status . > /dev/null
assert_no_reinit_since "$before"
echo "no full reinit"

printf "\n\n======promoting external .d.ts to global libdef triggers full reinit======\n"
before=$(reinit_count)
echo "declare var LiveGlobal: number;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======editing a global .d.ts triggers full reinit======\n"
before=$(reinit_count)
echo "declare var LiveGlobal: string;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======demoting global .d.ts to external triggers full reinit======\n"
before=$(reinit_count)
echo "export declare const standalone: number;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======adding declare global to external .d.ts triggers full reinit======\n"
before=$(reinit_count)
printf "export declare const standalone: number;\ndeclare global { var LiveGlobal: number; }\n" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======removing declare global from external .d.ts triggers full reinit======\n"
before=$(reinit_count)
echo "export declare const standalone: number;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======adding export as namespace to external .d.ts triggers full reinit======\n"
before=$(reinit_count)
printf "export declare const x: number;\nexport declare const standalone: number;\nexport as namespace LiveUmd;\n" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======removing export as namespace from external .d.ts triggers full reinit======\n"
before=$(reinit_count)
echo "export declare const standalone: number;" > standalone.d.ts
assert_ok "$FLOW" force-recheck standalone.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======adding and deleting a new global .d.ts triggers full reinit======\n"
before=$(reinit_count)
echo "declare var LiveGlobal: number;" > new_global.d.ts
assert_ok "$FLOW" force-recheck new_global.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
before=$(reinit_count)
rm new_global.d.ts
assert_ok "$FLOW" force-recheck new_global.d.ts
assert_errors "$FLOW" status .
assert_reinit_since "$before"
echo "full reinit"

printf "\n\n======lazy mode adding external .d.ts stays incremental======\n"
assert_ok "$FLOW" stop .
start_flow . --lazy
assert_ok "$FLOW" force-recheck --focus consumer.js
assert_errors "$FLOW" status .
before=$(reinit_count)
echo "export declare const val: number;" > dep.d.ts
assert_ok "$FLOW" force-recheck dep.d.ts
assert_errors "$FLOW" status .
assert_no_reinit_since "$before"
echo "no full reinit"
