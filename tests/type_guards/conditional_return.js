// Each branch of a returned conditional is checked like a `return` under its own
// path condition, so literal `true`/`false` branches get the same treatment as
// `return true;`/`return false;` statements.

function false_then(x: string | number | boolean): x is string {
  return typeof x === 'number' ? false : typeof x === 'string'; // okay
}

function false_else(x: string | number | boolean): x is string {
  return typeof x !== 'boolean' ? typeof x === 'string' : false; // okay
}

function nested(x: string | number | boolean): x is string {
  return typeof x === 'number' ? false : typeof x === 'boolean' ? false : true; // okay
}

function false_both(x: string | number): x is string {
  return typeof x === 'string' ? false : false; // error only on the first `false`
}

function true_wrong(x: string | number): x is string {
  return typeof x === 'number' ? true : false; // error x: number ~> string, and (negation) string ~> empty
}

// Statement-level `return false`, unchanged

function nested_ifs(x: ?(string | number)): x is string {
  if (x != null) {
    if (typeof x === 'number') {
      return false; // okay
    }
    return true; // okay
  }
  return false; // okay
}

function nested_error(x: ?string, flag: boolean): x is string {
  if (x != null) {
    if (flag) {
      if (x.length > 3) {
        return true;
      } else {
        return false; // error
      }
    }
    return true;
  }
  return false;
}

function or_condition(x: ?(string | number), flag: boolean): x is string {
  if (x == null || flag) {
    return false; // error
  }
  return typeof x === 'string';
}

// Branches that test a discriminant

type Foo = {type: 'foo', a: string};
type Bar = {type: 'bar', b: number};
type Baz = {type: 'baz'};

function discriminant(x: Foo | Bar | Baz): x is Bar {
  return x.type === 'foo' ? false : x.type === 'bar'; // okay
}

function discriminant_error(x: Foo | Bar | Baz, flag: boolean): x is Bar {
  return flag ? x.type === 'bar' : false; // error only on `false`: a Bar can reach it
}
