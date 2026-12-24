declare function isEmpty(value: unknown): boolean;

type C = {m?: ?{value: string}};

function and_operand(c: C) {
  if (c.m && !isEmpty(c.m)) {
    c.m as {value: string}; // okay
  }
}

function or_operand(c: ?C) {
  return !c?.m || isEmpty(c?.m) || (c?.m as {value: string}); // okay
}

function chain_base(c: ?C) {
  return !c?.m || isEmpty(c?.m?.value) || (c?.m as {value: string}); // okay
}

function nested(c: C) {
  if (c.m) {
    if (!isEmpty(c.m)) {
      c.m as {value: string}; // okay
    }
  }
}

function object_passed(c: C) {
  if (c.m) {
    if (!isEmpty(c)) {
      c.m as {value: string}; // error: the call may change `c.m`
    }
  }
}

declare class A {
  value: Array<string>;
}
declare class B {
  value: string | null;
}
declare function isString(value: unknown): value is string;

function negated_with_object_test(v: A | B) {
  return (
    (v instanceof B && v.value != null && isEmpty(v.value)) ||
    (v instanceof A && v.value.length > 0) // okay
  );
}

function negated_guard(x: A | B, y: ?string | number) {
  if (x instanceof B && y != null && isString(y)) {
  } else {
    y as null | void | number; // error: `x` may be an `A`
  }
}
