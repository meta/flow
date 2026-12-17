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
  ['type T = {a: string, b: number};', 'comma'],
  ['type T = {a: string; b: number};', 'semicolon'],
  ['type T = {a: string; b: number,};', 'semicolon'],
])('%s', (code, separator) => {
  expect(parse(code).body).toMatchObject([
    {right: {type: 'ObjectTypeAnnotation', separator}},
  ]);

  const babel = parse(code, {babel: true});
  expect(babel.program.body).toMatchObject([
    {right: {type: 'ObjectTypeAnnotation'}},
  ]);
  expect(babel).not.toHaveProperty('program.body.0.right.separator');
});

test.each(['type T = {};', 'type T = {a: string};', 'type T = {...};'])(
  '%s',
  code => {
    const ast = parse(code);
    expect(ast.body).toMatchObject([{right: {type: 'ObjectTypeAnnotation'}}]);
    expect(ast).not.toHaveProperty('body.0.right.separator');
  },
);

test.each([
  ['interface I {a: string; m(): void}', 'semicolon'],
  ['declare class C {a: string, m(): void}', 'comma'],
])('%s', (code, separator) => {
  expect(parse(code).body).toMatchObject([
    {body: {type: 'ObjectTypeAnnotation', separator}},
  ]);
});
