// @flow
// @check-jsdoc

type NumBox<T extends number> = { v: T };

// 1. Unresolved names: single-line, multiline with `* ` margin & `//` comment
/** @type {DoesNotExist} */
export const badVar = 1;

/**
 * Leading description
 * @type {
 *   Array<
 *     MissingInner
 *   >
 * }
 */
export const badMultiline = [];

/**
 * @type {{
 *   a: number, // inline comment inside multiline @type
 *   b: MissingAfterLineComment,
 * }}
 */
export const withLineComment = { a: 1, b: 2 };

// 2. Unresolved import() module and missing named export
/** @type {import('./no_such_module').Foo} */
export const badImportModule = {};

/** @type {import('./types').NoSuchExport} */
export const badImportExport = 1;

// 3. Missing / extra type arguments & generic bound violation
/** @type {Array} */
export const missingTarg = [];

/** @type {Array<string, number>} */
export const extraTarg = [];

/** @type {NumBox<string>} */
export const badBound = { v: 'a' };

// 4. Primary errors inside class, object, inline param, rest, and Closure function JSDoc
export class ErrInClass {
  /** @type {MissingClassField} */
  f = 1;
  /** @type {MissingPrivateField} */
  #pf = 1;
  /** @type {(a: MissingMethodParam) => MissingMethodRet} */
  m(a) { return a; }
  /** @type {MissingGetter} */
  get g() { return 1; }
  /** @type {MissingSetter} */
  set g(v) {}
}

export const errInObj = {
  /** @type {MissingObjProp} */
  p: 1,
  /** @type {(a: MissingObjMethodParam) => MissingObjMethodRet} */
  m(a) { return a; },
};

export function errInInlineParams(
  /** @type {MissingInlineParam} */ x,
  /** @type {Array<MissingInlineRest>} */ ...xs
): void {}

/** @type {function(this: { a: MissingInThis }, number): MissingInRet} */
export function closureMissing(x) {
  return x;
}

// 5. Invalid JSDoc type guards pointing directly into JSDoc
/** @type {(x: unknown) => nope is string} */
export function unknownGuardParam(x) {
  return typeof x === 'string';
}

/** @type {(x: unknown) => x is string} */
export async function asyncGuard(x) {
  return typeof x === 'string';
}

/** @type {(x: unknown) => x is string} */
export function* genGuard(x) {
  return typeof x === 'string';
}

/** @type {(x: string) => x is number} */
export function incompatibleGuard(x) {
  return false;
}

/** @type {(x: unknown) => x is string} */
export function destructuredGuard({ a }) {
  return typeof a === 'string';
}

/** @type {(x: unknown) => x is string} */
export function restGuard(...x) {
  return typeof x[0] === 'string';
}

// 6. unique symbol diagnostics pointing directly into JSDoc
/** @type {unique symbol} */
let badUniqueLet = Symbol('a');

export class UniqueClass {
  /** @type {unique symbol} */
  badInstance = Symbol('b');

  /** @type {unique symbol} */
  static badMutableStatic = Symbol('c');

  /** @type {unique symbol} */
  static readonly okStatic = Symbol('d');
}

// 7. Suppression targeting a primary error inside a single-line JSDoc comment
// $FlowFixMe[cannot-resolve-name]
/** @type {SuppressedSingleLine} */
export const suppressed1 = 1;
