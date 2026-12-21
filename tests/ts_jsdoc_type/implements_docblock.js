/**
 * @flow
 * @check-jsdoc
 * @typedef {import('./implements_types').Runnable} Runnable
 * @implements {Runnable}
 */
export class DocblockWorker {
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
}
