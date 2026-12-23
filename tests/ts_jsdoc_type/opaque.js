// @flow
// @check-jsdoc

declare export opaque type BaseTag;

/** @opaque Token */
declare const token: Token;
token as Token; // OK
1 as Token; // ERROR: ambient @opaque is opaque even inside its own file
token as number; // ERROR

/** @opaque Frag extends {BaseTag} */
declare const frag: Frag;
frag as BaseTag; // OK
frag as number; // ERROR
type IsInterface<T> = T extends interface {} ? 'yes' : 'no';
'no' as IsInterface<Frag>; // OK: true opaque type, not an interface brand
'yes' as IsInterface<Frag>; // ERROR

/** @opaque Bounded super {'a'} extends {string} */
declare const bounded: Bounded;
'a' as Bounded; // OK
'b' as Bounded; // ERROR
bounded as string; // OK
bounded as 'a'; // ERROR

/** @opaque UserID = {string} */
/** @type {(s: string) => UserID} */
export function makeUserID(s) {
  return s; // OK: transparent inside defining file
}
/** @type {(id: UserID) => string} */
export function unwrapUserID(id) {
  return id; // OK: transparent inside defining file
}

/** @opaque Label extends {string} = {string} */
/** @type {(s: string) => Label} */
export function makeLabel(s) {
  return s; // OK
}

/** @opaque Tag super {'a'} extends {string} = {'a' | 'b'} */
/** @type {Tag} */
export const okTag = 'b'; // OK inside defining file

// Bound violations
/** @opaque BadUpper extends {number} = {string} */ // ERROR
/** @opaque BadLower super {number} extends {string} = {string} */ // ERROR
/** @opaque BadAmbient super {number} extends {string} */ // ERROR

// Generic @opaque with @template
/**
 * @template T
 * @opaque Box extends {ReadonlyArray<T>} = {Array<T>}
 */
/** @type {<T>(items: Array<T>) => Box<T>} */
export function makeBox(items) {
  return items; // OK
}

/**
 * @template {string} K
 * @template [out V=number]
 * @typedef {{readonly key: K, readonly val: V}} BaseHandle
 */
/**
 * @template {string} K
 * @template [out V=number]
 * @opaque Handle extends {BaseHandle<K, V>}
 */
declare const handle: Handle<'k'>;
handle as BaseHandle<'k', number | string>; // OK (covariant V, default number)
declare const badHandle: Handle<number>; // ERROR: number does not satisfy string

// Multiple @typedef and @opaque in one comment, in source order
/**
 * @typedef {string} Str
 * @opaque MixedID extends {Str} = {Str}
 * @typedef {Array<MixedID>} MixedIDs
 */
['x'] as MixedIDs; // OK inside defining file
[1] as MixedIDs; // ERROR

// Forward reference
/** @type {LaterOpaque} */
const earlyOpaque = 1; // OK
/** @opaque LaterOpaque = {number} */

// Block-local @opaque (not exported)
function scoped() {
  /** @opaque LocalOpaque = {number} */
  /** @opaque LocalAmbient extends {string} */
  /** @type {LocalOpaque} */
  const n = 1;
  declare const la: LocalAmbient;
  la as string; // OK
  'x' as LocalAmbient; // ERROR: ambient is opaque inside block too
  return n;
}
/** @type {LocalOpaque} */
const outsideLocal = 1; // ERROR: LocalOpaque is local to `scoped`

// Description starting with `super` / `extends` / `=` without `{`
/** @opaque Described super clean opaque token */
declare const described: Described;
described as Described; // OK
1 as Described; // ERROR

// Unresolved name inside bound
/** @opaque Broken extends {Missing} */ // ERROR

// Invalid forms are not declared
/** @opaque string = {number} */
/** @opaque NS.Member = {number} */
/** @opaque BadOrder extends {string} super {'a'} */
/** @opaque BadImplOrder = {string} extends {number} */
/** @opaque BadDup extends {string} extends {number} */
/** @opaque BadGeneric<T> = {Array<T>} */
/** @opaque BadNoBrace = string */
declare const badOrder: BadOrder; // ERROR: BadOrder is not declared
declare const badImplOrder: BadImplOrder; // ERROR: BadImplOrder is not declared
declare const badDup: BadDup; // ERROR: BadDup is not declared
declare const badGeneric: BadGeneric; // ERROR: BadGeneric is not declared
declare const badNoBrace: BadNoBrace; // ERROR: BadNoBrace is not declared

// Clash with a written alias
/** @opaque Dup */
type Dup = string; // ERROR

// `@opaque` hides preceding `@type`, while a following `@type` applies
/** @type {string} */
/** @opaque HiddenBefore = {number} */
export const hiddenBefore = 1; // OK
/**
 * @type {string}
 * @opaque HiddenSameComment = {number}
 */
export const hiddenSameComment = 1; // OK
/**
 * @opaque ShownAfter = {number}
 * @type {ShownAfter}
 */
export const shownAfter = ''; // ERROR

// Tag inside a template literal bound is part of the bound
/**
 * @opaque OuterOpaque extends {`
 * @opaque InnerOpaque
 * `}
 */
declare const innerOpaque: InnerOpaque; // ERROR
