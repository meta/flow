// A conditional type that is not the same conditional type is related through its upper bound.
type In<Y, Z> = Y extends 1 ? (Z extends 2 ? 'a' : 'b') : empty;
function f1<X, Y, Z>(x: X extends 0 ? In<Y, Z> : empty): In<Y, Z> {
  return x; // ok
}
function f2<X, Y, Z>(x: X extends 0 ? In<Y, Z> : empty): In<Z, Y> {
  return x; // error: `In<Y, Z>` is not `In<Z, Y>`
}
function f3<X, Y, Z>(x: X extends 0 ? In<Y, Z> : 'c'): In<Y, Z> {
  return x; // error: 'c'
}

// The same conditional type is related by its type arguments.
function s1<Y, Z>(x: In<Y, Z>): In<Y, Z> {
  return x; // ok
}
function s2<Y, Z, W>(x: In<Y, Z>): In<Y, W> {
  return x; // error
}

// Nullish refinement filters nested conditional branches inside a stuck conditional's upper bound.
type SelectBranch<S> = S extends 'a'
  ? ['a', number]
  : S extends 'b'
    ? ['b', string]
    : void;

function refine_nested_stuck_conditional<S>(x: SelectBranch<S>) {
  if (x == null) {
    return;
  }
  const [tag, _val] = x; // ok
  tag as 'a' | 'b'; // ok
}

function coalesce_nested_stuck_conditional<S>(
  x: SelectBranch<S>,
): ['a', number] | ['b', string] {
  return x ?? ['a', 0]; // ok
}
