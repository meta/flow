// @flow
// @check-jsdoc

declare function numToStr(n: number): string;

/** @type {number | string} */
export const exportedVar = 1;

/** @type {(x: number) => string} */
export function exportedFn(x) {
  return numToStr(x);
}

type Op = (a: number, b: number) => number;

/** @type {Op} */
export function exportedAliasFn(a, b) {
  return a + b;
}

export class ExportedClass {
  /** @type {number | string} */
  field = 1;

  /** @type {(x: number) => boolean} */
  method(x) {
    return x > 0;
  }
}

/** @type {{ ok: boolean, value: number | string }} */
export default { ok: true, value: 1 };
