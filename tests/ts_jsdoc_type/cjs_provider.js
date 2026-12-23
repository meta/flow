// @flow
// @check-jsdoc

declare function numToStr(n: number): string;

/** @type {number | string} */
exports.foo = 1;

/** @type {(x: number) => string} */
exports.bar = (x) => numToStr(x);

/** @typedef {number} CjsNum */
/** @opaque CjsOpaque extends {string} = {string} */
/** @flow-no-export @typedef {number} CjsPrivate */
