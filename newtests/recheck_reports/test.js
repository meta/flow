/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow
 * @format
 */

import type {SuiteType} from '../Tester';
const {suite, test} = require('../Tester');

const START = ['start', '--wait', '--file-watcher', 'none', '.'];
const REPORTS = ['recheck-reports_unstable_exposed_for_testing'];
const recheck = (...args: Array<string>): Array<string> => [
  'force-recheck',
  '--no-auto-start',
  ...args,
];

module.exports = suite(({addFile, flowCmd, modifyFile, removeFile}) => [
  test('does not replay reports made before registration', [
    addFile('dep.js')
      .addFile('other.js')
      .flowCmd(START, undefined, false)
      .exitCodes([0]),
    modifyFile('dep.js', 'return 1;', 'return 2;')
      .flowCmd(recheck('dep.js'), undefined, false)
      .flowCmd(['status', '--no-auto-start', '.'], undefined, false)
      .exitCodes([0, 0]),
    flowCmd(REPORTS, undefined, false).stdout('[]').exitCodes([0]),
    modifyFile('other.js', '= 1;', '= 2;')
      .flowCmd(recheck('other.js'), undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .stdout('["other.js"]')
      .exitCodes([0, 0]),
    flowCmd(REPORTS, undefined, false).stdout('[]').exitCodes([0]),
  ]),
  test('reports a body edit, but not a dependent the check skips', [
    addFile('dep.js')
      .addFile('user.js')
      .flowCmd(START, undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .exitCodes([0, 0]),
    modifyFile('dep.js', 'return 1;', 'return 2;')
      .flowCmd(recheck('dep.js'), undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .stdout('["dep.js"]')
      .exitCodes([0, 0]),
  ]),
  test('reports the dependents a signature edit checks', [
    addFile('dep.js')
      .addFile('user.js')
      .flowCmd(START, undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .exitCodes([0, 0]),
    modifyFile(
      'dep.js',
      'f(): number {\n  return 1;',
      "f(): string {\n  return 'a';",
    )
      .flowCmd(recheck('dep.js'), undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .stdout('["dep.js", "user.js"]')
      .exitCodes([0, 0]),
  ]),
  test('reports an importer whose import resolves to a different provider', [
    addFile('dep.js')
      .addFile('dep.js', 'dep/index.js')
      .addFile('user.js')
      .flowCmd(START, undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .exitCodes([0, 0]),
    removeFile('dep.js')
      .flowCmd(recheck('dep.js'), undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .stdout('["dep.js", "user.js"]')
      .exitCodes([0, 0]),
  ]),
  test('reports a deleted file', [
    addFile('dep.js')
      .addFile('other.js')
      .flowCmd(START, undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .exitCodes([0, 0]),
    removeFile('other.js')
      .flowCmd(recheck('other.js'), undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .stdout('["other.js"]')
      .exitCodes([0, 0]),
  ]),
  test('reports unknown scope after missed changes', [
    addFile('dep.js')
      .flowCmd(START, undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .exitCodes([0, 0]),
    flowCmd(recheck('--missed-changes', 'notes.txt'), undefined, false)
      .flowCmd(REPORTS, undefined, false)
      .stdout('null')
      .exitCodes([0, 0]),
  ]),
  test(
    'reports unknown scope on a library reinit and on a saved-state reinit',
    [
      addFile('lib_g.js', 'lib/g.js')
        .addFile('lib_user.js')
        .addFile('saved_state_file_changes', '.flow.saved_state_file_changes')
        .modifyFile(
          'lib/g.js',
          'declare type G = number;',
          'declare type G = string;',
        )
        .flowCmd(START, undefined, false)
        .flowCmd(REPORTS, undefined, false)
        .exitCodes([0, 0]),
      flowCmd(
        ['save-state', '--out', '.flow.saved_state'],
        undefined,
        false,
      ).exitCodes([0]),
      modifyFile(
        'lib/g.js',
        'declare type G = string;',
        'declare type G = number;',
      )
        .flowCmd(recheck('lib/g.js'), undefined, false)
        .flowCmd(REPORTS, undefined, false)
        .stdout('null')
        .exitCodes([0, 0]),
      // Do not pass --missed-changes: that would produce its own unknown-scope report.
      modifyFile(
        'lib/g.js',
        'declare type G = number;',
        'declare type G = string;',
      )
        .flowCmd(recheck('--changed-mergebase', 'lib/g.js'), undefined, false)
        .flowCmd(REPORTS, undefined, false)
        .stdout('null')
        .exitCodes([0, 0]),
    ],
  ).flowConfig('saved_state_libdef_flowconfig'),
]) as SuiteType;
