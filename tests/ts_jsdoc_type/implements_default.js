// @flow
// @check-jsdoc

/** @typedef {import('./implements_types').Runnable} Runnable */

/** @implements {Runnable} */
export default class {
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
}
