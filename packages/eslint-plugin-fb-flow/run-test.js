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

const {RuleTester: ESLintTester} = require('eslint');
const flowEslint = require('flow-eslint');
const plugin = require('./index');

const ESLINT_MAJOR = Number(
  require('eslint/package.json').version.split('.')[0],
);

function createTester() {
  if (ESLINT_MAJOR >= 9) {
    return new ESLintTester({
      languageOptions: {
        ecmaVersion: 2022,
        sourceType: 'module',
        parser: flowEslint,
        parserOptions: {
          flow: 'all',
          useOxcParser: 'off',
        },
      },
    });
  }
  return new ESLintTester({
    parser: require.resolve('flow-eslint'),
    parserOptions: {
      ecmaVersion: 2022,
      sourceType: 'module',
      flow: 'all',
      useOxcParser: 'off',
    },
  });
}

function runTest(ruleName, testConfig) {
  const rule = plugin.rules[ruleName];
  if (rule == null) {
    throw new Error(`Invalid rule name '${ruleName}'.`);
  }

  const tester = createTester();
  tester.run(ruleName, rule, testConfig);
}

module.exports = runTest;
