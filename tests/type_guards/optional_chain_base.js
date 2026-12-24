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

declare function isVoid(thing: unknown): thing is void;
declare function isStringOrVoidOneSided(
  thing: unknown,
): implies thing is string | void;

function else_branch_void(x: ?{y: ?string}) {
  if (isVoid(x?.y)) {
    x as {...}; // error: null or undefined
  } else {
    x as {...}; // okay
  }
}

function else_branch_admits_undefined(x: ?{y: ?string}) {
  if (isStringOrVoid(x?.y)) {
  } else {
    x as {...}; // okay
  }
}

function one_sided_admits_undefined(x: ?{y: ?string}) {
  if (isStringOrVoidOneSided(x?.y)) {
    x as {...}; // error: null or undefined
  } else {
    x as {...}; // error: null or undefined
  }
}

function two_links(x: ?{y: ?{z: ?string}}) {
  if (isNonNull(x?.y?.z)) {
    x as {...}; // okay
    x.y as {...}; // okay
  }
}

function non_optional_link(x: ?{y: {z: ?string}}) {
  if (isNonNull(x?.y.z)) {
    x as {...}; // okay
  }
}

declare function assertNonNull(thing: ?string): asserts thing is string;
declare function assertStringOrVoid(
  thing: unknown,
): asserts thing is string | void;

function assertion(x: ?{y: ?string}) {
  assertNonNull(x?.y);
  x as {...}; // okay
  x.y as string; // okay
}

function assertion_admits_undefined(x: ?{y: ?string}) {
  assertStringOrVoid(x?.y);
  x as {...}; // error: null or undefined
}
