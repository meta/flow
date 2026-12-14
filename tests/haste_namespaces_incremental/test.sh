#!/bin/bash
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

echo "We start with conflicting Haste module providers"
assert_errors "$FLOW" status .
echo ""

echo "Rename .js into .js.flow, still conflicting"
mv web/JsConflict.js web/JsConflict.js.flow
assert_ok "$FLOW" force-recheck web/JsConflict.js web/JsConflict.js.flow
assert_errors "$FLOW" status .
echo ""

echo "Fix conflicting Haste module providers errors"
mv web/JsConflict.js.flow web/JsNoConflict.js
assert_ok "$FLOW" force-recheck web/JsConflict.js.flow web/JsNoConflict.js
assert_ok "$FLOW" status .
echo ""

echo "Reintroduce errors"
mv web/JsNoConflict.js web/JsConflict.js
assert_ok "$FLOW" force-recheck web/JsNoConflict.js web/JsConflict.js
assert_errors "$FLOW" status .
echo ""

echo "Common code cannot import a web-only module"
echo "import 'WebOnly';" > common/ImportsWebOnly.js
touch web/WebOnly.js
assert_ok "$FLOW" force-recheck common/ImportsWebOnly.js web/WebOnly.js
assert_errors "$FLOW" status .
echo ""

echo "Moving the module into common code fixes the import"
mv web/WebOnly.js common/WebOnly.js
assert_ok "$FLOW" force-recheck web/WebOnly.js common/WebOnly.js
assert_errors "$FLOW" status .
