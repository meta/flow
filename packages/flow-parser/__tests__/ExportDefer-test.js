/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict-local
 * @format
 */

'use strict';

import {parse} from '../__test_utils__/parse';

test.each([
  ['export defer {a} from "m";', 'ExportNamedDeclaration'],
  ['export defer * as ns from "m";', 'ExportAllDeclaration'],
])('%s', (code, estreeType) => {
  expect(parse(code).body).toMatchObject([{type: estreeType, phase: 'defer'}]);
  expect(parse(code, {babel: true}).program.body).toMatchObject([
    {type: 'ExportNamedDeclaration', phase: 'defer'},
  ]);
});
