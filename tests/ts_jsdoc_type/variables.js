// @flow
// @check-jsdoc

// Basic variable widening and checking
/** @type {number | string} */
let widened = 1;
widened = 'ok';
widened = true; // ERROR

/** @type {string} */
const badConst = 123; // ERROR

// Uninitialized variable
/** @type {boolean} */
let flag;
flag = true;
flag = 1; // ERROR

// Explicit Flow annotation takes precedence over JSDoc @type
/** @type {string} */
const explicitWins: number = 42;
const n1: number = explicitWins; // OK
const s1: string = explicitWins; // ERROR

// Multi-declarator
let /** @type {number} */ a = 1, /** @type {string} */ b = 'hi';
a = 'bad'; // ERROR
b = 2; // ERROR

// Empty array literal with JSDoc @type
/** @type {Array<number>} */
const emptyNums = [];
emptyNums[0] = 1; // OK
emptyNums[0] = 'bad'; // ERROR

// Destructuring
/** @type {{ x: number, y: string }} */
const { x, y } = { x: 1, y: 'hello' };
const nx: number = x; // OK
const sy: string = y; // OK
const badX: string = x; // ERROR

/** @type {[number, string]} */
const [t0, t1] = [1, 'a'];
const nt0: number = t0; // OK
const badT1: number = t1; // ERROR

// for..of and for..in
declare const nums: Array<number>;
for (/** @type {number | string} */ let item of nums) {
  item = 'ok';
  item = true; // ERROR
}

declare const dict: { [k: string]: number };
for (/** @type {string | number} */ let k in dict) {
  k = 1;
  k = false; // ERROR
}

// JSDoc type syntax normalization (?T, T?, *, Object, Function)
/** @type {?number} */
let prefixNullable = null;
prefixNullable = 1;
prefixNullable = undefined; // ERROR
prefixNullable = 'bad'; // ERROR

/** @type {string?} */
let postfixNullable = null;
postfixNullable = 'ok';
postfixNullable = 1; // ERROR

/** @type {*} */
const anyVal = 123;
const takeAny: string = anyVal; // OK

/** @type {Array.<number>} */
const dotArr = [1, 2, 3];
const firstNum: number = dotArr[0]; // OK
const badFirst: string = dotArr[0]; // ERROR

// Malformed JSDoc @type is silently ignored
/** @type {<<<invalid} */
const malformed = 1;
const malformedNum: number = malformed; // OK

// Forward-referenced type alias
/** @type {LaterType} */
const forwardRef = 'ok';
type LaterType = string;
const forwardStr: string = forwardRef; // OK
const forwardBad: number = forwardRef; // ERROR

// import() and typeof import()
/** @type {import('./types').User} */
const user = { name: 'Ada', age: 36 };
const userName: string = user.name; // OK
const badAge: string = user.age; // ERROR

/** @type {typeof import('./types').version} */
const ver = 42;
const badVer: string = ver; // ERROR

// unique symbol
/** @type {unique symbol} */
const sym = Symbol('s');
const sym2: typeof sym = sym; // OK
