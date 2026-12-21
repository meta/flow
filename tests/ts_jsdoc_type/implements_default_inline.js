// @flow
// @check-jsdoc

/** @typedef {import('./implements_types').Runnable} Runnable */

// Regression test: comment between `export default` and anonymous `class` must not panic packed_locs
export default /** @implements {Runnable} */ class {
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
};
