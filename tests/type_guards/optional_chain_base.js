function isNonNull(thing: ?string): thing is string {
  return thing != null;
}

function isStringOrVoid(thing: unknown): thing is string | void {
  return thing === undefined || typeof thing === 'string';
}

function then_branch(x: ?{y: ?string}) {
  if (isNonNull(x?.y)) {
    x as {...}; // okay
    x.y as string; // okay
  }
}

function else_branch(x: ?{y: ?string}) {
  if (isNonNull(x?.y)) {
  } else {
    x as {...}; // error: null or undefined
  }
}

function guard_admits_undefined(x: ?{y: ?string}) {
  if (isStringOrVoid(x?.y)) {
    x as {...}; // error: null or undefined
  }
}

declare class A {
  y: ?string;
  isB(y: ?string): this is B;
}
declare class B extends A {}

function this_guard(x: A) {
  if (x.isB(x?.y)) {
    x as B; // okay
  }
}
