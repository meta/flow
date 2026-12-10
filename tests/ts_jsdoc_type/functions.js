// @flow
// @check-jsdoc

declare function numToStr(n: number): string;
declare function strLen(s: string): number;

// Function declaration with literal function type
/** @type {(x: number, y?: string) => boolean} */
function check(x, y) {
  const n: number = x;
  const s: string | void = y;
  return n > 0 && s !== '';
}
check(1); // OK
check(1, 'a'); // OK
check('bad'); // ERROR
check(1, 2); // ERROR

// Function declaration with bad return caught
/** @type {(x: number) => string} */
function badReturn(x) {
  return x; // ERROR
}

// Generic function declaration
/** @type {<T>(x: T) => T} */
function identity(x) {
  /** @type {T} */
  const copy = x;
  return copy;
}
const idNum: number = identity(1); // OK
const idBad: string = identity(1); // ERROR

// `this` param in JSDoc function type
/** @type {(this: { count: number, ... }, delta: number) => number} */
function inc(delta) {
  return this.count + delta;
}
const goodHolder = { count: 1, inc };
const goodInc: number = goodHolder.inc(2); // OK
const badHolder = { count: 'bad', inc };
badHolder.inc(2); // ERROR

// Type guard in JSDoc function type
/** @type {(x: unknown) => x is string} */
function isStr(x) {
  return typeof x === 'string';
}
function useGuard(v: unknown) {
  if (isStr(v)) {
    const s: string = v; // OK
  }
}

// Non-literal function type alias on function declaration
type Transformer = (n: number) => string;
/** @type {Transformer} */
function toStr(n) {
  const ok: number = n;
  return numToStr(ok);
}
const ts1: string = toStr(1); // OK
toStr('bad'); // ERROR

/** @type {Transformer} */
function badAliasFn(n) {
  return n; // ERROR
}

// Per-parameter and rest-parameter JSDoc @type
function perParam(/** @type {number} */ a, /** @type {string} */ b) {
  return a + strLen(b);
}
perParam(1, 'ok'); // OK
perParam('bad', 'ok'); // ERROR

function destructuredParam(/** @type {{ k: number }} */ { k }) {
  const ok: number = k;
  const bad: string = k; // ERROR
}
destructuredParam({ k: 1 }); // OK
destructuredParam({ k: 'bad' }); // ERROR

function restAnnotated(/** @type {Array<number>} */ ...xs) {
  return xs[0];
}
restAnnotated(1, 2, 3); // OK
restAnnotated('bad'); // ERROR

// Rest parameter capturing tail of multi-param JSDoc function type
/** @type {(a: number, b: string, ...c: Array<boolean>) => void} */
function tailRest(a, ...rest) {
  const okA: number = a;
  const okB: string = rest[0];
  const okC: boolean = rest[1];
  const badB: number = rest[0]; // ERROR
}
tailRest(1, 'hi', true, false); // OK
tailRest(1, 2); // ERROR

// Rest-to-positional expansion (expanded params are optional)
/** @type {(...args: Array<number>) => number} */
function sumTwo(a, b) {
  return (a ?? 0) + (b ?? 0);
}
sumTwo(); // OK
sumTwo(1, 2, 3); // OK
sumTwo('bad', 2); // ERROR

// Fewer JS params than JSDoc signature (no rest)
/** @type {(a: number, b: string) => number} */
function ignoresSecond(a) {
  return a;
}
ignoresSecond(1, 'ok'); // OK
ignoresSecond(1, 2); // ERROR
ignoresSecond(1); // ERROR

// Explicit Flow annotation wins over JSDoc @type on function params
/** @type {(x: string) => string} */
function explicitParamWins(x: number): number {
  return x;
}
const ep: number = explicitParamWins(1); // OK
explicitParamWins('bad'); // ERROR

// Arrow function via variable JSDoc @type
/** @type {(x: number) => string} */
const arrowFn = (x) => numToStr(x);
const afOk: string = arrowFn(1); // OK
arrowFn('bad'); // ERROR

// Function static property with JSDoc @type
function withStatic(): void {}
/** @type {number | string} */
withStatic.tag = 1;
withStatic.tag = 'ok'; // OK
withStatic.tag = false; // ERROR
