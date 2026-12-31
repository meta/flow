/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @format
 * @oncall flow
 */

'use strict';

const runTest = require('../../run-test');

runTest('no-flow-enums-object-mapping', {
  valid: [
    'const o = {A: 1, B: 2};',
    'const o = {[Foo.A]: 1, [Foo.B]: 2};',
    'const o = {[Foo[x] as string]: 1};',
    'const o = {[Foo.B]: 2};',
    'const o = {[String(x)]: 2};',
    'const o = {[f(Foo.A)]: 1};',
    'const o = {[Foo.A as string]: 1, ...Bar};',
    'const o = {[x as string]: 1};',
    'const o = {[Foo.A as T]: 1};',
    'const o = {};',
  ],
  invalid: [
    {
      code: 'const o = {[String(Foo.A)]: 1, [String(Foo.B)]: 2};',
      errors: [
        {
          messageId: 'message',
        },
      ],
    },
    {
      code: 'const o = {[Foo.A as string]: 1, [Foo.B as string]: 3};',
      errors: [
        {
          messageId: 'message',
        },
      ],
    },
    {
      code: 'const o = {[(Foo.A as string)]: 1, [(Foo.B as string)]: 2};',
      errors: [
        {
          messageId: 'message',
        },
      ],
    },
  ],
});
