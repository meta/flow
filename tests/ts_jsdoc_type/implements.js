// @flow
// @check-jsdoc

/** @typedef {import('./implements_types').Runnable} Runnable */
/** @typedef {import('./implements_types').Named} Named */
/**
 * @template T
 * @typedef {import('./implements_types').BoxIface<T>} BoxIface
 */

/**
 * @implements {Runnable}
 * @implements {Named}
 */
export class GoodWorker {
  name = 'ok';
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
}

/** @implements {Runnable} */
export class BadWorker {
  /** @type {(input: string) => string} */
  run(input) {
    return input; // ERROR: string is incompatible with number
  }
}

/** @implements Runnable */
export class UnbracedBad {
  /** @type {(input: string) => string} */
  run(input) {
    return input; // ERROR
  }
}

/** @implements {BoxIface<?number>} */
export class GoodBox {
  /** @type {number | null} */
  value = null;
}

/** @implements {BoxIface<number>} */
export class BadBox {
  value = 'wrong'; // ERROR
}

/** @implements BoxIface<number> */
export class UnbracedGenBad {
  value = 'wrong'; // ERROR
}

/**
 * @typedef {interface { tag: string }} Tagged
 * @implements {Tagged}
 */
export class SameCommentTypedef {
  tag = 123; // ERROR: number is incompatible with string
}

/**
 * @implements {Runnable}
 * @typedef {interface { ignoredBefore: number }} IgnoredBefore
 */
export class ImplBeforeTypedef {
  // @implements before @typedef in the same comment is hidden (no crash, no error)
  /** @type {() => string} */
  run() {
    return 'ignored';
  }
}

// Two separate JSDoc comments: only the last JSDoc comment attaches (matches TS)
/** @implements {Runnable} */
/** @implements {Named} */
export class TwoComments {
  name = 123; // ERROR from Named only (Runnable in earlier comment is ignored)
}

// Inline import() is not supported by @implements (matches TS)
/** @implements {import('./implements_types').Runnable} */
export class InlineImportIgnored {
  /** @type {() => string} */
  run() {
    return 'ignored';
  }
}

// Variable declaration with class expression
/** @implements {Runnable} */
export const ConstClassBad = class {
  /** @type {(input: string) => string} */
  run(input) {
    return input; // ERROR
  }
};

/** @implements {Runnable} */
export const ConstNamedClassGood = class NamedInner {
  /** @type {(input: string) => number} */
  run(input) {
    return input.length;
  }
};

// Comment on RHS class expression after `=` does not attach (matches TS)
export const InlineExprIgnored = /** @implements {Runnable} */ class {
  /** @type {() => string} */
  run() {
    return 'ignored';
  }
};

// Explicit Flow `implements` takes precedence over JSDoc @implements
/** @implements {Runnable} */
export class ExplicitWins implements Named {
  name = 'ok';
}

// Nested class inside a method does not inherit outer @implements
/** @implements {Named} */
export class OuterClass {
  name = 'outer';
  /** @type {() => Runnable} */
  make() {
    /** @implements {Runnable} */
    class LocalBad {
      /** @type {(input: string) => string} */
      run(input) {
        return input; // ERROR
      }
    }
    return new LocalBad();
  }
}

// Same-line multiple @implements tags (Bug #9)
/** @implements {Runnable} @implements {Named} */
export class SameLineMulti {
  name = 123; // ERROR from Named
  /** @type {(input: string) => string} */
  run(input) {
    return input; // ERROR from Runnable
  }
}

// Unclosed `{` does not poison subsequent @implements tag (Bug #10)
/**
 * @implements {Unclosed
 * @implements {Named}
 */
export class AfterUnclosed {
  name = 123; // ERROR from Named
}

// Destructuring variable declaration with class init (Bug #2, matches TS)
/** @implements {Named} */
export const {staticProp} = class {
  static staticProp = 1;
  name = 123; // ERROR from Named
};

// Identifier assignment (matches TS)
/** @type {unknown} */
let assignedCls;
/** @implements {Named} */
assignedCls = class {
  name = 123; // ERROR from Named
};

// Object property class expression (matches TS)
export const objWithClass = {
  /** @implements {Named} */
  Worker: class {
    name = 123; // ERROR from Named
  },
};

// Earlier @implements comment followed by @typedef comment: typedef wins, no panic (Bug #3)
/** @implements {Named} */
/** @typedef {interface { z: number }} LaterTypedef */
export class AfterLaterTypedef {
  name = 123; // OK: @implements in earlier comment is not attached
}
