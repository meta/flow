// @flow

// Without the check-jsdoc pragma, JSDoc @type annotations are ignored even when
// experimental.check_jsdoc=true in .flowconfig.

/** @type {number} */
const ignored = 'not a number';
const s: string = ignored; // OK

/** @type {(x: number) => string} */
function ignoredFn(x: string): string {
  return x;
}
ignoredFn('ok'); // OK

/** @typedef {number} IgnoredTypedef */
declare const t: IgnoredTypedef; // ERROR
