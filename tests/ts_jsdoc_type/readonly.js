// @flow
// @check-jsdoc

const COMP = 'comp';

export class ReadonlyFields {
  /** @readonly */
  a = 1;

  /** @readonly @type {number} */
  b = 2;

  /** @type {number} @readonly */
  c = 3;

  /** @readonly @type {number} */
  uninit;

  /** @readonly @type {string | null} */
  #priv = null;

  /** @readonly @type {number} */
  static S = 10;

  /** @readonly @type {number} */
  [COMP] = 4;

  // Separate comments: only the last JSDoc comment attaches (matches TS)
  /** @readonly */
  /** @type {number} */
  notReadonly = 5;

  constructor() {
    this.a = 10; // OK in constructor
    this.b = 20; // OK in constructor
    this.uninit = 30; // OK in constructor
    this.#priv = 'init'; // OK in constructor
  }

  /** @type {() => void} */
  mutate() {
    this.a = 99; // ERROR: cannot assign to readonly property
    this.b = 99; // ERROR
    this.c = 99; // ERROR
    this.uninit = 99; // ERROR
    this.#priv = 'bad'; // ERROR: cannot assign to readonly private field
    ReadonlyFields.S = 99; // ERROR: cannot assign to readonly static field
    this[COMP] = 99; // ERROR: cannot assign to readonly computed field
    this.notReadonly = 99; // OK (earlier @readonly comment ignored)
  }
}

const inst = new ReadonlyFields();
const ra: number = inst.a; // OK
inst.a = 1; // ERROR
inst.b = 1; // ERROR
ReadonlyFields.S = 1; // ERROR
inst.notReadonly = 1; // OK

// Object literals with @readonly
export const roObj = {
  /** @readonly */
  x: 1,
  /** @readonly @type {string} */
  y: 'hi',
  /** @readonly */
  nested: {mutable: 1},
  /** @readonly */
  /** @type {number} */
  separateNotReadonly: 2,
};

roObj.x = 2; // ERROR
roObj.y = 'no'; // ERROR
roObj.nested = {mutable: 2}; // ERROR
roObj.nested.mutable = 2; // OK: @readonly is shallow, not deeply frozen
roObj.separateNotReadonly = 3; // OK

const localComputed = {
  /** @readonly */
  [COMP]: 1,
};
localComputed[COMP] = 2; // ERROR

const localNamed = {
  /** @readonly */
  flag: false,
};
localNamed.flag = true; // ERROR

// @readonly on variables is ignored (matches TS)
/** @readonly */
let roVar = 1;
roVar = 2; // OK
