/**
 * @flow
 * @check-jsdoc
 * @opaque DocOpaque extends {string}
 * @type {number}
 */
export const docblockOpaqueTyped = 'a'; // ERROR

declare const d: DocOpaque;
d as string; // OK
'a' as DocOpaque; // ERROR
