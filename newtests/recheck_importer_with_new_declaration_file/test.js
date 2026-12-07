/*
 * @flow
 */

import type {SuiteType} from '../Tester';
const {suite, test} = require('../Tester');

// `r.js` imports `p.js`, which starts untyped. One recheck makes `p.js` typed and adds
// `r.js.flow`, which writes `r.js`'s heap entry without reparsing `r.js`. `r.js` must still be
// rechecked against the typed `p.js`, and so must later edits to `p.js`. The server runs without a
// file watcher, so nothing but the explicit `force-recheck` tells it about the edits, and
// `full-check` checks the same files from scratch.
const STATUS = ['status', '--no-auto-start', '--strip-root', '.'];
const FULL_CHECK = ['full-check', '--strip-root', '.'];
const STRING_ERROR = `
          Error -------------------------------------------------------------------------------------------------------- r.js:3:26
          Cannot assign \`n\` to \`t\` because \`string\` [1] is incompatible with \`number\` [2]. [incompatible-type]
             r.js:3:26
             3| export const t: number = n;
                                         ^
          References:
             p.js:2:17
             2| export const n: string = 'x';
                                ^^^^^^ [1]
             r.js:3:17
             3| export const t: number = n;
                                ^^^^^^ [2]
          Found 1 error
        `;
const BOOLEAN_ERROR = `
          Error -------------------------------------------------------------------------------------------------------- r.js:3:26
          Cannot assign \`n\` to \`t\` because \`boolean\` [1] is incompatible with \`number\` [2]. [incompatible-type]
             r.js:3:26
             3| export const t: number = n;
                                         ^
          References:
             p.js:2:17
             2| export const n: boolean = true;
                                ^^^^^^^ [1]
             r.js:3:17
             3| export const t: number = n;
                                ^^^^^^ [2]
          Found 1 error
        `;

module.exports = (suite(({addFile, flowCmd}) => [
  test('rechecks an importer whose declaration file appears', [
    addFile('p.js')
      .addFile('r.js')
      .flowCmd(
        ['start', '--wait', '--file-watcher', 'none', '.'],
        undefined,
        false,
      )
      .exitCodes([0]),
    flowCmd(STATUS, undefined, false).stdout('No errors!').exitCodes([0]),
    addFile('p_typed.js', 'p.js')
      .addFile('r.js.flow')
      .flowCmd(
        ['force-recheck', '--no-auto-start', 'p.js', 'r.js.flow'],
        undefined,
        false,
      )
      .exitCodes([0]),
    flowCmd(STATUS, undefined, false).stdout(STRING_ERROR).exitCodes([2]),
    flowCmd(FULL_CHECK, undefined, false).stdout(STRING_ERROR).exitCodes([2]),
    addFile('p_boolean.js', 'p.js')
      .flowCmd(['force-recheck', '--no-auto-start', 'p.js'], undefined, false)
      .exitCodes([0]),
    flowCmd(STATUS, undefined, false).stdout(BOOLEAN_ERROR).exitCodes([2]),
    flowCmd(FULL_CHECK, undefined, false).stdout(BOOLEAN_ERROR).exitCodes([2]),
  ]),
]): SuiteType);
