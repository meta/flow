#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

hash_query() {
  local response hashes
  response=$("$FLOW" query "$@" '{"fields":["flow.content_hash"]}') || return 1
  hashes=$(printf '%s\n' "$response" | sed -nE 's/.*"files":\[("[0-9a-f]{16}"(,"[0-9a-f]{16}")*)\].*/\1/p')
  if [ -z "$hashes" ]; then
    echo "expected at least one content hash in: $response" >&2
    return 1
  fi
  printf '%s\n' "$hashes"
}

report() {
  # $1: label, $2: actual condition ("yes"/"no")
  echo "$1: $2"
}

# The listen loop withholds native changes outside the cookie barrier so the plain read
# deterministically still sees the old committed hash.
export FLOW_TEST_DFIND_WITHHOLD_CHANGES=1
start_flow .

baseline=$(hash_query) || exit 1
printf '// @flow\nconst x = "changed";\n' > a.js

stale=$(hash_query) || exit 1
report "plain read is stale (change withheld from the listen loop)" \
  "$([ "$stale" = "$baseline" ] && echo yes || echo no)"

fresh=$(hash_query --wait-for-filesystem=true) || exit 1
report "--wait-for-filesystem observes the change" \
  "$([ "$fresh" != "$baseline" ] && echo yes || echo no)"

# The monitor can serialize requests from the concurrent clients. Each client still
# must return the second edit, not just the first edit seen by the previous barrier.
printf '// @flow\nconst x = "concurrent";\n' > a.js
rm -f cc_rc.* cc_out.*
for i in 1 2 3 4; do
  (hash_query --wait-for-filesystem=true > "cc_out.$i"; echo $? > "cc_rc.$i") &
done
wait
all_ok=yes
all_fresh=yes
for i in 1 2 3 4; do
  [ "$(cat "cc_rc.$i")" = "0" ] || all_ok=no
  h=$(cat "cc_out.$i")
  { [ -n "$h" ] && [ "$h" != "$fresh" ]; } || all_fresh=no
done
rm -f cc_rc.* cc_out.*
report "concurrent --wait-for-filesystem all succeed (no deadlock)" "$all_ok"
report "concurrent --wait-for-filesystem all observe the change" "$all_fresh"
