// @flow
// @check-jsdoc

// Edge cases verified from adversarial review:

// 1. Unsound JSDoc type guard must be rejected by body consistency check
/** @type {(x: unknown) => x is string} */
function fakeIsStr(x) {
  return true; // ERROR: type-guard-consistency
}

// 2. Renamed JSDoc type-guard parameter maps by position to JS parameter
/** @type {(val: unknown) => val is string} */
function renamedGuard(x) {
  return typeof x === 'string'; // OK
}
function useRenamed(v: unknown) {
  if (renamedGuard(v)) {
    const s: string = v; // OK
  }
}

// 3. Closure constructor type `function(new: Ret, ...params)` (return precedes params)
declare class Widget {
  constructor(x: number): void;
}
/** @type {function(new: Widget, x: number)} */
export const WidgetCtor = Widget;

// 4. Class method JSDoc `this` param applies inside method body
class ClassWithThis {
  x: number = 1;
  /** @type {(this: { y: string }) => string} */
  m() {
    const leak: number = this.x; // ERROR: property `x` missing in `{ y: string }`
    return this.y; // OK
  }
}

// 5. Generic JSDoc function whose tparam shares the function's own name
/** @type {<sameName>(x: sameName) => sameName} */
function sameName(x) {
  return x;
}
const snOk: number = sameName(1); // OK
const snBad: string = sameName(1); // ERROR

// 6. Generic object literal method resolves <T> in body
const genericObj = {
  /** @type {<T>(x: T) => T} */
  id(x) {
    /** @type {T} */
    const copy = x;
    return copy;
  },
};
const goOk: number = genericObj.id(1); // OK
const goBad: string = genericObj.id(1); // ERROR

// 7. No outer comment leakage into nested declarations/assignments
/** @type {() => Array<number>} */
export default () => {
  const arr = [];
  arr.push(1);
  return arr;
};

/** @type {string} */
export class NoLeakClass {
  m(): number {
    const x = 1;
    return x; // OK (does NOT steal `string`)
  }
}

declare function sink(v: unknown): void;
const target = { x: 1 };
/** @type {string} */
sink((target.x = 2)); // OK (does NOT steal `string` for nested assign)

// 8. Rest-to-positional allows 0-arg call; trailing ...rest with no extra params gets []
/** @type {(...args: Array<number>) => number} */
function sumOptional(a, b) {
  return (a ?? 0) + (b ?? 0);
}
sumOptional(); // OK
sumOptional(1); // OK
sumOptional('bad'); // ERROR

/** @type {(a: number) => void} */
function trailingEmptyRest(a, ...rest) {
  const n: number = a;
  const empty: [] = rest; // OK
}
trailingEmptyRest(1); // OK

// 9. unique symbol in for..of rejected
declare const syms: Array<symbol>;
for (/** @type {unique symbol} */ const s of syms) { // ERROR: unique symbol loop binding
  sink(s);
}

// 10. Consume pragma-free first-line assignment export
const firstAssign = require('./no_pragma_first_line_assign');
const faName: string = firstAssign.firstLineUser.name; // OK
const faBad: number = firstAssign.firstLineUser.name; // ERROR

// 11. Default-param arrow inside JSDoc type-guard function must not steal the guard
/** @type {(x: unknown, y?: number) => x is string} */
function guardWithDefault(x, y = (() => 1)()) {
  return true; // ERROR: incompatible-type-guard
}

// 12. Function-typed getter JSDoc @type must not install a type guard on outer bindings
const v = 1;
const objWithFnGetter = {
  /** @type {(v: unknown) => v is string} */
  get fn() {
    return (x: unknown): x is string => typeof x === 'string';
  },
};
const getterGuardCheck: (v: unknown) => v is string = objWithFnGetter.fn; // OK

// 13. Outer identifier assignment JSDoc comment must not leak into nested member assign
let outerFn: unknown;
/** @type {string} */
outerFn = () => {
  const o: { p: number } = { p: 1 };
  o.p = 2; // OK
};
