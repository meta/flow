/**
 * @flow
 * @check-jsdoc
 * @flow-no-export
 * @typedef {string} DocPrivate
 * @typedef {DocPrivate} DocPublic
 */
'' as DocPrivate; // OK
1 as DocPrivate; // ERROR
