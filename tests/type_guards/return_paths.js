// When a function returns false, the check follows every path to that point and
// applies all the refinements on it, not just the last one.

type Foo = {type: 'foo', a: string};
type Bar = {type: 'bar', b: number};
type Baz = {type: 'baz'};

declare function log(): void;
declare function check(x: unknown): boolean;

function early_returns(x: Foo | Bar | Baz): x is Foo | Bar {
  if (x.type === 'foo') return true;
  if (x.type === 'bar') return true;
  return false; // okay
}

function early_returns_error(x: Foo | Bar | Baz): x is Foo | Bar {
  if (x.type === 'foo') return true;
  return false; // error: x can be a Bar
}

function switch_cases(x: Foo | Bar | Baz): x is Foo | Bar {
  switch (x.type) {
    case 'foo':
    case 'bar':
      return true;
    default:
      return false; // okay
  }
}

function early_return_then_predicate(x: unknown): x is string | number {
  if (typeof x === 'string') return true;
  return typeof x === 'number'; // okay
}

function refined_on_both_paths(x: string | number | boolean, flag: boolean): x is string | number {
  if (flag) {
    if (typeof x === 'string') return true;
  } else {
    if (typeof x === 'string') return true;
    log();
  }
  if (typeof x === 'number') return true;
  return false; // okay
}

function refined_on_one_path(x: string | number, flag: boolean): x is string {
  if (flag) {
    if (typeof x === 'string') return true;
  } else {
    if (check(x)) throw new Error();
  }
  return false; // error: x can be a string when `flag` is false
}
