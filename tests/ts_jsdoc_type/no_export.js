// @flow
// @check-jsdoc

// Private imported alias referenced by an exported typedef.
/** @flow-no-export @typedef {import('./typedefs').User} PrivateUser */
/** @typedef {{readonly owner: PrivateUser}} PublicEnvelope */

/** @type {PrivateUser} */
const okLocal = {name: 'a', age: 1}; // OK
/** @type {PrivateUser} */
const badLocal = {name: 'a', age: '1'}; // ERROR

// Generic private helper (both `@flow-no-export` before and after `@template`)
// used for an unreferenced type-level assertion: still checked locally, not exported.
/**
 * @flow-no-export
 * @template Expected
 * @template {Expected} Actual
 * @typedef {Actual} PrivateAssert
 */
/** @flow-no-export @typedef {PrivateAssert<number, number>} OkAssert */
/** @flow-no-export @typedef {PrivateAssert<number, string>} BadAssert */ // ERROR

/**
 * @template T
 * @flow-no-export
 * @typedef {{readonly items: Array<T>}} PrivateGenericAfterTemplate
 */
/** @typedef {PrivateGenericAfterTemplate<string>} PublicFromPrivateGeneric */

// Private `@opaque` (both ambient and with impl)
/** @flow-no-export @opaque PrivateAmbient extends {string} */
/** @flow-no-export @opaque PrivateImpl extends {string} = {string} */
declare const pa: PrivateAmbient;
pa as string; // OK
'raw' as PrivateAmbient; // ERROR: ambient opaque even inside file
'raw' as PrivateImpl; // OK: transparent inside defining file

// Multiple declarations in one comment: `@flow-no-export` applies only to the next one.
/**
 * @flow-no-export
 * @typedef {number} PrivateFirst
 * @typedef {Array<PrivateFirst>} PublicSecond
 */
[1] as PublicSecond; // OK
['x'] as PublicSecond; // ERROR

// Trailing `@flow-no-export` does not affect an earlier `@typedef`, and a separate comment
// does not affect the next comment's `@typedef`.
/** @typedef {number} PublicTrailing @flow-no-export */
/** @flow-no-export */
/** @typedef {string} PublicSeparateComment */

// `@flow-no-export` inside a template literal does not affect a following `@typedef`.
/**
 * @typedef {`
 * @flow-no-export
 * `} PublicTemplate
 * @typedef {number} PublicAfterTemplate
 */

// Multiple `@flow-no-export` declarations in one comment keep distinct types
// (verifies NodeCache keying by `id.loc` rather than shared `comment_loc`).
/**
 * @flow-no-export @typedef {number} SameCommentNum
 * @flow-no-export @typedef {string} SameCommentStr
 * @flow-no-export @opaque SameCommentOpA extends {number} = {number}
 * @flow-no-export @opaque SameCommentOpB extends {string} = {string}
 */
1 as SameCommentNum; // OK
'a' as SameCommentStr; // OK
'a' as SameCommentNum; // ERROR
1 as SameCommentStr; // ERROR
1 as SameCommentOpA; // OK
'a' as SameCommentOpB; // OK
'a' as SameCommentOpA; // ERROR
1 as SameCommentOpB; // ERROR

// `@flow-no-export` does not suppress `@type` checking on value exports.
/**
 * @flow-no-export
 * @type {number}
 */
export const typedValue = 'bad'; // ERROR

export const okValue = 1;
