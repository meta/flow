#!/bin/bash -e
# Copyright (c) Meta Platforms, Inc. and affiliates.
#
# This source code is licensed under the MIT license found in the
# LICENSE file in the root directory of this source tree.

# only run on tags
if [[ "$GITHUB_REF_NAME" = "" ]]; then exit 0; fi

echo "Publishing flow-estree";
npm publish ./dist/npm-flow-estree.tgz;

echo "Publishing flow-parser";
npm publish ./dist/npm-flow-parser.tgz;

echo "Publishing flow-eslint";
npm publish ./dist/npm-flow-eslint.tgz;

echo "Publishing flow-transform";
npm publish ./dist/npm-flow-transform.tgz;

# Depends on the four packages above at exact versions, so it goes after them.
echo "Publishing flow-api-translator";
npm publish ./dist/npm-flow-api-translator.tgz;

echo "Publishing flow-remove-types";
npm publish ./dist/npm-flow-remove-types.tgz;

echo "Publishing flow-node";
npm publish ./dist/npm-flow-node.tgz;

echo "Publishing flow-upgrade";
npm publish ./dist/npm-flow-upgrade.tgz;
