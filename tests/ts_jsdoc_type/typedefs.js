// @flow
// @check-jsdoc

/** @typedef {{name: string, age: number}} User */

/** @type {User} */
const okUser = {name: 'a', age: 1}; // OK
/** @type {User} */
const badUser = {name: 'a', age: '1'}; // ERROR

/**
 * A multi-line typedef with a description.
 *
 * @typedef {{
 *   readonly id: string, // line comment inside the type
 *   readonly label: string | null,
 * }} Item
 */
function label(/** @type {Item} */ item) {
  return item.label;
}
label({id: '1', label: null}); // OK
label({id: 1, label: null}); // ERROR

/**
 * @typedef {string} First
 * @typedef {Array<First>} Second
 */
['a'] as Second; // OK
[1] as Second; // ERROR

// Declared after its use, like a type alias.
/** @type {Later} */
const early = 1; // OK
/** @typedef {number} Later */

function scoped() {
  /** @typedef {number} Local */
  /** @type {Local} */
  const n = 1;
  return n;
}
/** @type {Local} */
const outside = 1; // ERROR: Local is local to `scoped`

/** @typedef {Missing} Broken */ // ERROR

// Not declared: a reserved name, a namespace member, and an object typedef with
// `@property` tags.
/** @typedef {number} string */
/** @typedef {number} NS.Member */
/**
 * @typedef {Object} WithProperties
 * @property {string} a
 */
/** @type {WithProperties} */
const withProperties = {a: ''}; // ERROR

/** @typedef {number} Dup */
type Dup = string; // ERROR

/** @typedef {string} Punctuated, with a description */
'' as Punctuated; // OK

// A typedef hides the `@type` tags written before it.
/** @type {string} */
/** @typedef {number} Hidden */
export const hidden = 1; // OK
/**
 * @type {string}
 * @typedef {number} HiddenInComment
 */
export const hiddenInComment = 1; // OK
/**
 * @typedef {number} Shown
 * @type {Shown}
 */
export const shown = ''; // ERROR

// A tag inside the type of a typedef is part of the type.
/**
 * @typedef {`
 * @typedef {string} Inner
 * `} Outer
 */
declare export const inner: Inner; // ERROR

export const value = 1;
