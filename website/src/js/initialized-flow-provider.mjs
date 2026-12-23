/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @check-jsdoc
 * @format
 */

import {spawn} from 'child_process';

/**
 * @typedef {{
 *   start: {line: number, column: number},
 *   end: {line: number, column: number},
 * }} CheckContentsLocation
 */

/**
 * @typedef {{
 *   descr: string,
 *   loc: CheckContentsLocation,
 * }} CheckContentsMessage
 */

/**
 * @typedef {{
 *   descr: string,
 *   loc?: CheckContentsLocation,
 * }} CheckContentsExtraMessage
 */

/**
 * @typedef {{
 *   message: Array<CheckContentsExtraMessage>,
 *   children?: Array<CheckContentsInfoTree>,
 * }} CheckContentsInfoTree
 */

/**
 * @typedef {{
 *   errors: Array<{
 *     message: Array<CheckContentsMessage>,
 *     extra?: Array<CheckContentsInfoTree>,
 *     error_codes: Array<string> | null | undefined,
 *   }>,
 * }} CheckContentsResult
 */

/**
 * @typedef {{
 *   line: number,
 *   column: number,
 * }} ReferenceLocation
 */

const MAX_UNRESOLVED_CHECK_CONTENTS = 10;
let unresolvedCheckContents = 0;
/** @type {Array<() => unknown>} */
const checkContentsQueue = [];

/** @type {(input: string) => Promise<CheckContentsResult>} */
async function checkContents(input) {
  const flowProcess = spawn(process.env.FLOW_BIN_PATH || 'flow', [
    'check-contents',
    '--json',
    '--flowconfig-name',
    '.flowconfig.snippets',
  ]);
  flowProcess.stdin.end(input, 'utf8');
  let json = '';
  for await (const data of flowProcess.stdout) {
    json += data.toString();
  }
  return JSON.parse(json);
}

/** @type {(input: string) => Promise<CheckContentsResult>} */
async function rateLimitedCheckContents(input) {
  return new Promise((resolve, reject) => {
    const run = async () => {
      unresolvedCheckContents++;
      try {
        resolve(await checkContents(input));
      } catch (error) {
        reject(error);
      } finally {
        unresolvedCheckContents--;
        const next = checkContentsQueue.shift();
        if (next != null) {
          next();
        }
      }
    };

    if (unresolvedCheckContents < MAX_UNRESOLVED_CHECK_CONTENTS) {
      run();
    } else {
      checkContentsQueue.push(run);
    }
  });
}

/**
 * @type {(
 *   extra: Array<CheckContentsInfoTree> | null | undefined,
 * ) => {[key: string]: ReferenceLocation}}
 */
function getReferenceLocations(extra) {
  /** @type {{[key: string]: ReferenceLocation}} */
  const referenceLocations = {};

  /** @type {(infoTree: CheckContentsInfoTree) => void} */
  const visitInfoTree = infoTree => {
    for (const {descr, loc} of infoTree.message) {
      const match = /^\[(\d+)\]$/.exec(descr);
      if (match != null && loc != null) {
        referenceLocations[match[1]] = {
          line: loc.start.line,
          column: loc.start.column,
        };
      }
    }
    for (const child of infoTree.children ?? []) {
      visitInfoTree(child);
    }
  };

  for (const infoTree of extra ?? []) {
    visitInfoTree(infoTree);
  }

  return referenceLocations;
}

/**
 * @type {(
 *   code: string,
 *   options?: {[key: string]: boolean},
 * ) => Promise<string>}
 */
export default async function getFlowMeta(code, options = {}) {
  if (process.env.NO_INLINE_FLOW_ERRORS) {
    return JSON.stringify({errors: [], options});
  }
  const errors = (await rateLimitedCheckContents(code)).errors.map(
    ({message, extra, error_codes}) => {
      const errorCode = (error_codes && error_codes[0]) || null;
      let fullDescription = message.map(({descr}) => descr).join(' ');

      // Strip error code tag from description text — Flow includes it inline
      // but we display it separately as a badge
      if (errorCode) {
        fullDescription = fullDescription
          .replace(`. [${errorCode}]`, '.')
          .replace(`[${errorCode}] `, '')
          .replace(`[${errorCode}]`, '');
      }

      return {
        messages: message.map(({loc, descr}) => ({
          startLine: loc.start.line,
          startColumn: loc.start.column,
          endLine: loc.end.line,
          endColumn: loc.end.column,
          description: descr,
        })),
        referenceLocations: getReferenceLocations(extra),
        fullDescription,
        errorCode,
      };
    },
  );
  return JSON.stringify({errors, options});
}
