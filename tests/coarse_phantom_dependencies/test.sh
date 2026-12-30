#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

check_matches_full() {
  "$FLOW" status --no-auto-start --strip-root . > server.out || true
  "$FLOW" full-check --strip-root . > full.out || true
  grep -e '^Error -' -e '^Cannot' server.out > server.errs || true
  grep -e '^Error -' -e '^Cannot' full.out > full.errs || true
  if diff server.errs full.errs > /dev/null; then
    echo "server matches full-check"
  else
    echo "server DOES NOT match full-check"
    echo "--- server ---"
    cat server.out
    echo "--- full ---"
    cat full.out
  fi
}

link() {
  mkdir -p "$(dirname "$2")"
  MSYS=winsymlinks:nativestrict CYGWIN=winsymlinks:nativestrict ln -s "$1" "$2"
}

mkdir -p sub node_modules
cat > a.js <<'EOF'
import x from './missing';
import s from './shadowed';
import h from 'MissingHaste';
import p from 'pkg';
x as number;
s as number;
h as number;
p as number;
EOF
cat > sub/b.js <<'EOF'
import {v} from 'subpkg';
v as string;
EOF
printf 'export default 1;\n' > shadowed.js
printf 'export const u: number = 1;\n' > unrelated.js

start_flow . --saved-state-fetcher none

printf "=== 1. Initial errors ===\n"
assert_errors "$FLOW" status --no-auto-start --strip-root .

printf "\n=== 2. Unrelated new file in existing dir does not disturb errors ===\n"
printf 'export const fresh: number = 2;\n' > fresh.js
assert_ok "$FLOW" force-recheck --no-auto-start fresh.js
check_matches_full

printf "\n=== 3. Phantom relative file becomes real ===\n"
printf 'export default "not-a-number";\n' > missing.js
assert_ok "$FLOW" force-recheck --no-auto-start missing.js
assert_errors "$FLOW" status --no-auto-start --strip-root .
check_matches_full

printf "\n=== 4. Higher-priority shadowing .d.ts becomes real ===\n"
printf 'declare const s: string;\nexport default s;\n' > shadowed.d.ts
assert_ok "$FLOW" force-recheck --no-auto-start shadowed.d.ts
assert_errors "$FLOW" status --no-auto-start --strip-root .
check_matches_full

printf "\n=== 5. Missing Haste module becomes real ===\n"
printf 'export default "haste-str";\n' > MissingHaste.js
assert_ok "$FLOW" force-recheck --no-auto-start MissingHaste.js
assert_errors "$FLOW" status --no-auto-start --strip-root .
check_matches_full

printf "\n=== 6. Missing sub/node_modules directory becomes real ===\n"
mkdir -p sub/node_modules/subpkg
printf '{"name":"subpkg","main":"lib.js"}\n' > sub/node_modules/subpkg/package.json
printf 'export const v: number = 1;\n' > sub/node_modules/subpkg/lib.js
assert_ok "$FLOW" force-recheck --no-auto-start \
  sub/node_modules/subpkg/package.json sub/node_modules/subpkg/lib.js
assert_errors "$FLOW" status --no-auto-start --strip-root .
check_matches_full

printf "\n=== 7. Delete and re-create a dependency (phantom re-armed on delete) ===\n"
rm missing.js
assert_ok "$FLOW" force-recheck --no-auto-start missing.js
check_matches_full
printf 'export default 42;\n' > missing.js
assert_ok "$FLOW" force-recheck --no-auto-start missing.js
check_matches_full

printf "\n=== 8. Symlinked package into node_modules, retarget, and in-place edit ===\n"
mkdir -p store/pkg@1
printf '{"name":"pkg","main":"main.js"}\n' > store/pkg@1/package.json
printf 'export default 123;\n' > store/pkg@1/main.js
link ../store/pkg@1 node_modules/pkg
assert_ok "$FLOW" force-recheck --no-auto-start store/pkg@1/package.json store/pkg@1/main.js
check_matches_full
printf 'export default "edited";\n' > store/pkg@1/alt.js
printf '{"name":"pkg","main":"alt.js"}\n' > store/pkg@1/package.json
assert_ok "$FLOW" force-recheck --no-auto-start store/pkg@1/package.json store/pkg@1/alt.js
check_matches_full
printf '{"name":"pkg","main":"main.js"}\n' > store/pkg@1/package.json
assert_ok "$FLOW" force-recheck --no-auto-start store/pkg@1/package.json
check_matches_full

printf "\n=== 8b. Symlinked package without package.json into missing node_modules dir ===\n"
mkdir -p nosubpkg_dir store/nolinkpkg
printf 'import v from "nolinkpkg"; v as number;\n' > nosubpkg_dir/use.js
assert_ok "$FLOW" force-recheck --no-auto-start nosubpkg_dir/use.js
check_matches_full
printf 'export default "from-symlink-no-pkgjson";\n' > store/nolinkpkg/index.js
link ../../store/nolinkpkg nosubpkg_dir/node_modules/nolinkpkg
assert_ok "$FLOW" force-recheck --no-auto-start store/nolinkpkg/index.js
check_matches_full
rm -rf nosubpkg_dir store/nolinkpkg
assert_ok "$FLOW" force-recheck --no-auto-start nosubpkg_dir/use.js store/nolinkpkg/index.js

printf "\n=== 9. Saved state preserves coarse phantom deps ===\n"
rm MissingHaste.js
assert_ok "$FLOW" force-recheck --no-auto-start MissingHaste.js
assert_ok "$FLOW" save-state --out .flow.saved_state > /dev/null
assert_ok "$FLOW" stop
printf 'export default 99;\n' > MissingHaste.js
printf 'MissingHaste.js\n' > .flow.saved_state_file_changes
start_flow . --saved-state-fetcher local --saved-state-no-fallback
assert_errors "$FLOW" status --no-auto-start --strip-root .
check_matches_full
assert_ok "$FLOW" stop

printf "\n=== 10. lazy_node_modules + coarse_phantom_dependencies (discovery, waves, and saved-state js /// <reference>) ===\n"
cat > .flowconfig <<'EOF'
[options]
all=true
experimental.coarse_phantom_dependencies=true
experimental.lazy_node_modules=true
experimental.typescript_library_definition_support=true
file_watcher=none
module.system=haste
EOF
rm -rf sub node_modules store .flow.saved_state .flow.saved_state_file_changes \
  a.js missing.js shadowed.js shadowed.d.ts MissingHaste.js unrelated.js fresh.js
mkdir -p node_modules/@types/mytypes node_modules/shadowpkg sub
printf 'declare const globalMyTypes: number;\n' > node_modules/@types/mytypes/index.d.ts
printf '/// <reference types="mytypes" />\nexport const g: number = globalMyTypes;\n' > js_ref.js
printf 'export default 1;\n' > node_modules/shadowpkg/foo.js
printf 'import x from "shadowpkg/foo"; x as number;\n' > shadow_consumer.js
printf 'import v from "subpkg"; v as number;\n' > sub/x.js
printf 'export const a = 1;\n' > trigger.js
printf 'require("latepkg") as number;\n' > app.js
start_flow . --lazy-mode true --saved-state-fetcher none
assert_ok "$FLOW" force-recheck --focus app.js js_ref.js shadow_consumer.js sub/x.js trigger.js
assert_errors "$FLOW" status --no-auto-start --strip-root .

# 10a. Deferred node_modules package becomes real.
mkdir -p node_modules/latepkg
printf '{"main":"index.js"}\n' > node_modules/latepkg/package.json
printf 'module.exports = "late-str";\n' > node_modules/latepkg/index.js
assert_ok "$FLOW" force-recheck --no-auto-start \
  node_modules/latepkg/package.json node_modules/latepkg/index.js
assert_errors "$FLOW" status --no-auto-start --strip-root .

# 10b. Mid-discovery phantom hit into a previously missing sub/node_modules dir.
mkdir -p sub/node_modules/subpkg
printf 'export default "from-sub-nm";\n' > sub/node_modules/subpkg/index.js
printf 'import "./sub/node_modules/subpkg/index.js";\n' > trigger.js
assert_ok "$FLOW" force-recheck --no-auto-start trigger.js
check_matches_full

# 10c. Wave-discovered .js.flow shadows existing shadowpkg/foo.js during full re-resolution.
printf 'import "./later_missing";\n' > wait_missing.js
assert_ok "$FLOW" force-recheck --focus --no-auto-start wait_missing.js
printf 'declare export default string;\n' > node_modules/shadowpkg/foo.js.flow
printf 'import "shadowpkg/foo";\n' > later_missing.js
assert_ok "$FLOW" force-recheck --no-auto-start later_missing.js
assert_errors "$FLOW" status --no-auto-start --strip-root .
check_matches_full

# 10d. Saved state preserves js_ref.js `/// <reference types="mytypes" />` across phantom re-resolution.
printf 'import "./ss_missing";\n' > ss_wait.js
assert_ok "$FLOW" force-recheck --focus --no-auto-start ss_wait.js
assert_ok "$FLOW" save-state --out .flow.saved_state > /dev/null
assert_ok "$FLOW" stop
printf 'export default 1;\n' > ss_missing.js
printf 'ss_missing.js\n' > .flow.saved_state_file_changes
start_flow . --lazy-mode true --saved-state-fetcher local --saved-state-no-fallback
assert_ok "$FLOW" force-recheck --focus --no-auto-start \
  app.js js_ref.js shadow_consumer.js sub/x.js trigger.js wait_missing.js ss_wait.js
assert_errors "$FLOW" status --no-auto-start --strip-root .
check_matches_full
assert_ok "$FLOW" stop

rm -f server.out full.out server.errs full.errs
