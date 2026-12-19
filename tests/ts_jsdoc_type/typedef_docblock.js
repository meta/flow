/**
 * @flow
 * @check-jsdoc
 * @typedef {string} DocblockString
 * @type {number}
 */
export const docblockTyped = 'a'; // ERROR

'' as DocblockString; // OK
