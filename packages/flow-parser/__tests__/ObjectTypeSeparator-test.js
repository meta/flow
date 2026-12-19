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
  ['type T = {\n  a: string\n  b: number;\n};', 'semicolon'],
  ['type T = {\n  a: string\n  b: number,\n};', 'comma'],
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

test.each([
  'type T = {};',
  'type T = {a: string};',
  'type T = {...};',
  'type T = {\n  foo: boolean\n  bar: boolean\n}',
  'type T = {|\n  foo: boolean\n  bar: boolean\n|}',
  'type T = {\n  foo: boolean\n  ...\n}',
  'type T = {\n  a: B\n  <T>(x: T): void\n  extends: boolean\n  [key: string]: number\n}',
])('%s', code => {
  const ast = parse(code);
  expect(ast.body).toMatchObject([{right: {type: 'ObjectTypeAnnotation'}}]);
  expect(ast).not.toHaveProperty('body.0.right.separator');

  const babel = parse(code, {babel: true});
  expect(babel.program.body).toMatchObject([
    {right: {type: 'ObjectTypeAnnotation'}},
  ]);
  expect(babel).not.toHaveProperty('program.body.0.right.separator');
});

test.each([
  ['interface I {a: string; m(): void}', 'semicolon'],
  ['declare class C {a: string, m(): void}', 'comma'],
])('%s', (code, separator) => {
  expect(parse(code).body).toMatchObject([
    {body: {type: 'ObjectTypeAnnotation', separator}},
  ]);
});

test.each([
  'interface I {\n  a: string\n  m(): void\n}',
  'declare class C {\n  a: string\n  m(): void\n}',
])('%s', code => {
  const ast = parse(code);
  expect(ast.body).toMatchObject([{body: {type: 'ObjectTypeAnnotation'}}]);
  expect(ast).not.toHaveProperty('body.0.body.separator');
});

test.each([
  'type T = { a: string b: number };',
  'type T = {| a: string b: number |};',
  'interface I { a: string b: number }',
  'declare class C { a: string b: number }',
])('same-line missing separator fails: %s', code => {
  expect(() => parse(code)).toThrow();
});
