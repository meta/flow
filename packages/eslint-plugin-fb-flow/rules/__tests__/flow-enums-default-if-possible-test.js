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

runTest('flow-enums-default-if-possible', {
  valid: [
    'enum Status {}',
    'enum Status {Active, Off}',
    'enum Status of string { Active, Off }',
    'enum Status {Active = "Active", Off = "off"}',
    'enum Num { A = 1, B = 2 }',
    {
      code: 'declare enum E { A = "A", B = "B" }',
      filename: 'lib.d.ts',
    },
  ],
  invalid: [
    {
      code: `
enum Status {
  Active = "Active"
}`,
      errors: [{messageId: 'defaultIfPossible'}],
      output: `
enum Status {
  Active
}`,
    },
    {
      code: `
enum Status {
  Active = "Active",
}`,
      errors: [{messageId: 'defaultIfPossible'}],
      output: `
enum Status {
  Active,
}`,
    },
    {
      code: `
enum Status {
  Active = "Active",
  Off = "Off",
}`,
      errors: [{messageId: 'defaultIfPossible'}],
      output: `
enum Status {
  Active,
  Off,
}`,
    },
    {
      code: 'enum Status of string { Active = "Active" }',
      errors: [{messageId: 'defaultIfPossible'}],
      output: 'enum Status of string { Active }',
    },
    {
      code: `
enum Status {
  Active = "Active",
  ...
}`,
      errors: [{messageId: 'defaultIfPossible'}],
      output: `
enum Status {
  Active,
  ...
}`,
    },
    {
      code: 'enum Status { Active /* comment */ = "Active" }',
      errors: [{messageId: 'defaultIfPossible'}],
      output: null,
    },
    {
      code: `
enum Status {
  Active = "Active",
  Off /* keep */ = "Off",
}`,
      errors: [{messageId: 'defaultIfPossible'}],
      output: null,
    },
  ],
});
