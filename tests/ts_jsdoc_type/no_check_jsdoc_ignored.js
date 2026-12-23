// @flow

// Without the check-jsdoc pragma, JSDoc @type and @typedef annotations are
// ignored.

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

/** @opaque IgnoredOpaque = {number} */
declare const o: IgnoredOpaque; // ERROR

interface I {
  x: number;
}
/** @implements {I} */
class IgnoredImplements {
  x: string = 'ok'; // OK: @implements ignored without @check-jsdoc
  /** @readonly */
  r: number = 1;
}
new IgnoredImplements().r = 2; // OK: @readonly ignored without @check-jsdoc
