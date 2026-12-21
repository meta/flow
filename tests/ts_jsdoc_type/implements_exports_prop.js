// @flow
// @check-jsdoc

/** @typedef {import('./implements_types').Runnable} Runnable */

/** @implements {Runnable} */
exports.Worker = class {
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
};
