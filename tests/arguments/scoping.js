// Top-level and top-level arrow: `arguments` is not in scope.
arguments; // error: cannot-resolve-name
const topArrow = () => arguments; // error: cannot-resolve-name
type TopTypeof = typeof arguments; // error: cannot-resolve-name
class TopClass {
  x: unknown = arguments; // error: cannot-resolve-name
}

// Non-arrow functions bind `arguments: IArguments`.
function fnDecl() {
  arguments as IArguments; // ok
  arguments.forEach(() => {}); // error: prop-missing
  const arrow = () => {
    arguments as IArguments; // ok
    arguments.forEach(() => {}); // error: prop-missing
  };
}

async function asyncFn() {
  arguments as IArguments; // ok
}

function* genFn() {
  arguments as IArguments; // ok
}

hook useFoo() {
  arguments as IArguments; // ok
  arguments.forEach(() => {}); // error: prop-missing
}

const fnExpr = function () {
  arguments as IArguments; // ok
  arguments.forEach(() => {}); // error: prop-missing
};

// Class methods, constructors, getters, setters bind `arguments`.
class C {
  constructor() {
    arguments as IArguments; // ok
    arguments.forEach(() => {}); // error: prop-missing
  }
  m() {
    arguments as IArguments; // ok
    arguments.forEach(() => {}); // error: prop-missing
  }
  mThis(this: C) {
    arguments as IArguments; // ok
    arguments.forEach(() => {}); // error: prop-missing
  }
  static sm() {
    arguments as IArguments; // ok
    arguments.forEach(() => {}); // error: prop-missing
  }
  get x(): IArguments {
    return arguments; // ok
  }
  set x(_v: unknown) {
    arguments as IArguments; // ok
  }
}

// Object literal methods, getters, setters bind `arguments`.
const obj = {
  m() {
    arguments as IArguments; // ok
    arguments.forEach(() => {}); // error: prop-missing
  },
  get x(): IArguments {
    return arguments; // ok
  },
  set x(_v: unknown) {
    arguments as IArguments; // ok
  },
};

// Record methods bind `arguments`; record field initializers forbid `arguments`.
record R {
  a: number,
  m(): IArguments {
    return arguments; // ok
  }
  static sm(): IArguments {
    return arguments; // ok
  }
}

function recordInsideFn() {
  record InnerR {
    x: unknown = arguments, // error: illegal-arguments
    static y: unknown = arguments, // error: illegal-arguments
    m(): IArguments {
      return arguments; // ok
    }
  }
}

// Parameter defaults and type parameters of non-arrow functions see `arguments`.
function defaultParams(
  a: IArguments = arguments,
  b: () => IArguments = () => arguments,
) {
  a as IArguments; // ok
  b() as IArguments; // ok
  a.forEach(() => {}); // error: prop-missing
}

function tparamBound<T extends typeof arguments>(x: T) {
  x.length as number; // ok
  x.forEach(() => {}); // error: prop-missing
}

declare function declFn(): typeof arguments;
declFn() as IArguments; // ok
declFn().forEach(() => {}); // error: prop-missing

// Interface method signatures do NOT bind `arguments` (matching TS).
interface Iface {
  m(): typeof arguments; // error: cannot-resolve-name
}

// Class property initializers inside a function cannot reference `arguments`.
function classInsideFn() {
  class Inner {
    x: unknown = arguments; // error: illegal-arguments
    y: () => unknown = () => arguments; // error: illegal-arguments
    z: () => IArguments = function () {
      return arguments; // ok: inner function's arguments
    };
    static s: unknown = arguments; // error: illegal-arguments
    #p: unknown = arguments; // error: illegal-arguments
    static #sp: unknown = arguments; // error: illegal-arguments
    annotOk: typeof arguments = null as any; // ok: type annotation
    // `typeof arguments` inside property initializer is also rejected (same as value read).
    typeofInInit: unknown = ((null as any) as typeof arguments); // error: illegal-arguments
    refiA: unknown = arguments
      ? (((null as any) as typeof arguments), arguments) // error: illegal-arguments (3x)
      : null;
    refiB: unknown = arguments
      ? (arguments, ((null as any) as typeof arguments)) // error: illegal-arguments (3x)
      : null;
    nestedClass: unknown = class Deep {
      d: unknown = arguments; // error: illegal-arguments
      dm(): IArguments {
        return arguments; // ok: Deep#dm's arguments
      }
    };
    m(): IArguments {
      return arguments; // ok
    }
  }
}

// Component syntax does not bind `arguments`, even when nested inside a function.
component MyComp() {
  arguments; // error: cannot-resolve-name
  return null;
}

function fnWithNestedComponent() {
  component NestedComp() {
    arguments; // error: cannot-resolve-name
    return null;
  }
}

// Type vs value namespace: `arguments` is not a type name.
function typeVsValue() {
  type T = typeof arguments;
  const t: T = arguments; // ok
  t as IArguments; // ok
  declare const bad: arguments; // error: cannot-resolve-name
}
