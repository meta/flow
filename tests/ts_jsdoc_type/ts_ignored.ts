/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @check-jsdoc
 */

// @flow

// JSDoc @type is ignored in TypeScript files
/** @type {string} */
const x = 1;
const ok: number = x; // OK (NOT string!)
const bad: string = x; // ERROR

interface I {
  x: number;
}
/** @implements {I} */
class IgnoredImplements {
  x: string = 'ok'; // OK: @implements ignored in .ts files
  /** @readonly */
  r: number = 1;
}
new IgnoredImplements().r = 2; // OK: @readonly ignored in .ts files

/** @opaque IgnoredTsOpaque = {number} */
declare const o: IgnoredTsOpaque; // ERROR: @opaque ignored in .ts files
