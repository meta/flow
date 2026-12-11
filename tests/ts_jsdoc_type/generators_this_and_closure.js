// @flow
// @check-jsdoc

// 1. Sync & async generators (including object literal & class methods) with TYield/TReturn/TNext
/** @type {() => Generator<number, string, boolean>} */
export function* syncGen() {
  const nextVal: number = yield 'bad-yield'; // 2 ERRORs: TNext & TYield
  return 123; // ERROR: TReturn
}

/** @type {() => AsyncGenerator<number, string, boolean>} */
export async function* asyncGen() {
  const nextVal: number = yield 'bad-yield'; // 2 ERRORs: TNext & TYield
  return 123; // ERROR: TReturn
}

export const asyncAndGenObj = {
  /** @type {(x: number) => Promise<string>} */
  async am(x) { return x; }, // ERROR
  /** @type {() => Generator<number, void, boolean>} */
  *gm() {
    const badNext: number = yield 'bad'; // 2 ERRORs: TNext & TYield
  },
};

// Dead yield inside JSDoc-annotated generator must be typed as empty (not mixed)
/** @type {() => Generator<number, void, string>} */
export function* deadYieldInGen() {
  return;
  (yield 1).length; // ERROR: unreachable-code only (no prop-missing on mixed)
}

// JSDoc type guard on generator must not cause recursive-definition cycle on yield*
/** @type {(x: unknown) => x is string} */
function* guardGenNoCycle(x) {
  const n = yield 1;
  yield* [n];
}

// 2. Closures & default params capturing JSDoc `this:` in function declarations
/** @type {(this: { count: number }) => () => number} */
export function makeGetter() {
  const inner = () => this.count;
  const bad: string = inner(); // ERROR
  return inner;
}

/** @type {<T>(this: { tag: T }) => () => T} */
export function makeGenericGetter() {
  const inner = () => this.tag;
  const bad: number = inner(); // ERROR
  return inner;
}

/** @type {(this: { x: number }, y?: number) => number} */
export function defaultThis(y = this.x) {
  const bad: string = y; // ERROR
  return y;
}

// 3. Multiple JSDoc / non-JSDoc comments before a declaration
/** Description only */
/** @type {number} */
export const twoJsdocsLast = 'bad'; // ERROR

/** @type {number} */
/** @deprecated trailing JSDoc without @type */
export const twoJsdocsFirst = 'bad'; // ERROR

/** @type {number} */
/** @type {const} */
export const constBlocksEarlierType = 'ok'; // OK: @type {const} stops earlier @type

/** @type {number} */
/** @type {invalid syntax} */
export const invalidBlocksEarlierType = 'ok'; // OK: invalid @type stops earlier @type

/** @type {number} */
/** @type {} */
export const emptyBlocksEarlierType = 'ok'; // OK: empty @type stops earlier @type

/** @type {number} */
// line comment between @type and decl
export const lineCommentAfterJsdoc = 'bad'; // ERROR

/** @type {number} */
/* plain block comment between @type and decl */
export const plainBlockAfterJsdoc = 'bad'; // ERROR

// 4. Closure syntax: Object<V>, Object<K, V>, object, function(new:/this:/=/...)
/** @type {Object<number>} */
export const dict1 = { a: 1 };
dict1.b = 'bad'; // ERROR

/** @type {Object<string, number>} */
export const dict2 = { a: 1 };
dict2.b = 'bad'; // ERROR

/** @type {object} */
export const badObjPrim = 123; // ERROR

export class CtorTarget {
  v: number;
  constructor(v: number) { this.v = v; }
}
/** @type {function(new: CtorTarget, number)} */
export let closureCtor = CtorTarget;
const okCtor: CtorTarget = new closureCtor(1); // OK
const badCtor: CtorTarget = new closureCtor('bad'); // ERROR

/** @type {function(number, string=): boolean} */
export function closureOpt(a, b) {
  const bad: number = b; // 2 ERRORs: string & undefined -> number
  return true;
}

/** @type {function(...number): number} */
export function closureVar(...xs) {
  return xs.length;
}
closureVar('bad'); // ERROR

/** @type {function(new: { a: ?number }, ?string, ...?boolean)} */
export let megaClosure = null; // ERROR

// 5. Variadic tuple rest slicing & empty rest tail
/** @type {(...args: [number, string, ...Array<boolean>]) => void} */
export function tupleRest(a, b, ...rest) {
  const badA: string = a; // ERROR
  const badB: number = b; // ERROR
  const badR: number = rest[0]; // ERROR
}
tupleRest('bad', 1, 'bad'); // 3 ERRORs

/** @type {(a: number, b: string) => void} */
export function emptyRestTail(a, b, ...extra) {
  const badLen: string = extra.length; // ERROR
  const badElem = extra[0]; // ERROR: out of bounds on []
}

// 6. Classes: inheritance override, static/private/readonly/async/generator, constructor param, <T>
export class Base {
  /** @type {(x: number) => number} */
  compute(x) { return x; }
}
export class Derived extends Base {
  /** @type {(x: string) => number} */
  compute(x) { return x.length; } // ERROR: override param incompatible
}

export class StaticAndPrivate {
  /** @type {number | string} */
  static sf = 1;
  /** @type {number | string} */
  static #sp = 1;
  /** @type {number} */
  readonly ro = 'bad'; // ERROR
  /** @type {(x: number) => string} */
  static sm(x) { return x; } // ERROR
  /** @type {(x: number) => string} */
  #pm(x) { return x; } // ERROR
  /** @type {() => Generator<number, void, boolean>} */
  *gm() {
    const badNext: number = yield 'bad'; // 2 ERRORs
  }
  constructor(/** @type {number} */ x) {}
  test() {
    StaticAndPrivate.#sp = 'ok';
    StaticAndPrivate.#sp = false; // ERROR
    this.#pm('bad'); // ERROR
  }
}
new StaticAndPrivate('bad'); // ERROR

export class GenericBox<C> {
  item: C;
  constructor(item: C) { this.item = item; }
  /** @type {<U>(f: (c: C) => U) => U} */
  map(f) { return f(this.item); }
}
const gb = new GenericBox(42);
const gbBad: number = gb.map((n) => String(n)); // ERROR

// 7. Generic <T> shadowing outer type T, typeof forward ref, indexed/keyof/mapped, C-style for
type T = string;
/** @type {<T>(x: T) => T} */
export function shadowT(x) {
  const outerCheck: T = 'ok'; // ERROR: T is function's generic T, not outer string
  return x;
}

/** @type {typeof laterVal} */
export const forwardTypeof = 'bad'; // ERROR
const laterVal = 42;

type Info = { id: number, name: string };
/** @type {Info['id']} */
export const idxAccess = 'bad'; // ERROR
/** @type {keyof Info} */
export const keyofVal = 'nope'; // ERROR
/** @type {{ [K in keyof Info]: boolean }} */
export const mappedVal = { id: true, name: 123 }; // ERROR

for (/** @type {number | string} */ let i = 0; i !== 'done'; ) {
  i = 'ok';
  i = false; // ERROR
}

// 8. Export between keyword and decl, nested member assign, anonymous default export fn
export /** @type {number} */ const exportBetweenConst = 'bad'; // ERROR
export /** @type {(x: number) => string} */ function exportBetweenFn(x) {
  return x; // ERROR
}

const deep: { b: { c?: number } } = { b: {} };
/** @type {number} */
deep.b.c = 'bad'; // ERROR

/** @type {(x: number) => string} */
export default function(x) {
  return x; // ERROR
}
