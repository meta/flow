// @flow
// @check-jsdoc

declare function numToStr(n: number): string;

const COMP_KEY = 'comp';

class Box {
  /** @type {number | string} */
  value = 1;

  /** @type {boolean} */
  uninit;

  /** @type {string} */
  static label = 'box';

  /** @type {number | string} */
  #secret = 0;

  /** @type {number | string} */
  [COMP_KEY] = 1;

  // Explicit Flow annotation takes precedence
  /** @type {string} */
  explicit: number = 1;

  constructor() {
    this.uninit = true;
    this.value = 'ok';
    this.#secret = 'hidden';
    this[COMP_KEY] = 'str';
    this.value = false; // ERROR
    this.#secret = false; // ERROR
  }

  /** @type {(x: number) => string} */
  format(x) {
    return numToStr(x);
  }

  /** @type {string} */
  get title() {
    return 't';
  }

  /** @type {number} */
  set count(v) {
    const ok: number = v;
    const bad: string = v; // ERROR
  }

  /** @type {(x: number) => number} */
  static dbl(x) {
    return x * 2;
  }
}

const box = new Box();
const bv: number | string = box.value; // OK
const bfmt: string = box.format(1); // OK
box.format('bad'); // ERROR
const bt: string = box.title; // OK
box.count = 1; // OK
box.count = 'bad'; // ERROR
const bd: number = Box.dbl(2); // OK
const be: number = box.explicit; // OK
const beBad: string = box.explicit; // ERROR

// Object literals: Init, Method, Get, Set, Computed
type Mapper = (n: number) => string;

const obj = {
  /** @type {number | string} */
  a: 1,
  /** @type {number} */
  badInit: 'oops', // ERROR
  /** @type {(x: number) => string} */
  m(x) {
    return numToStr(x);
  },
  /** @type {Mapper} */
  aliasMethod(n) {
    return numToStr(n);
  },
  /** @type {number} */
  get g() {
    return 1;
  },
  /** @type {string} */
  set s(v) {
    const ok: string = v;
    const bad: number = v; // ERROR
  },
  /** @type {number | string} */
  [COMP_KEY]: 1,
};

obj.a = 'ok'; // OK
obj.a = false; // ERROR
const om: string = obj.m(1); // OK
obj.m('bad'); // ERROR
const oam: string = obj.aliasMethod(1); // OK
obj.aliasMethod('bad'); // ERROR
const og: number = obj.g; // OK
obj.s = 'ok'; // OK
obj.s = 1; // ERROR
obj[COMP_KEY] = 'ok'; // OK
obj[COMP_KEY] = false; // ERROR

// Property assignment with JSDoc @type
const bag: { x?: number | string } = {};
/** @type {number | string} */
bag.x = 1;
bag.x = 'ok'; // OK
bag.x = false; // ERROR
