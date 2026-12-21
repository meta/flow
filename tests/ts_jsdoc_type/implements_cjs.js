// @flow
// @check-jsdoc

/** @typedef {import('./implements_types').Runnable} Runnable */

/** @implements {Runnable} */
module.exports = class CjsWorker {
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
};
