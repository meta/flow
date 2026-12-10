type T1<X> = T1<X> // error: cyclic
type T2<X> = ?T2<X> // error: cyclic
type A<X> = B<X>
type B<X> = A<X> // error: cyclic
type I<X> = I<X> & I<X> // error: cyclic

function conditionTest(t1: T1<string>, t2: T2<number>, a: A<string>, i: I<string>) {
    if (t1) {} // ok
    if (t2) {} // ok
    if (a) {} // ok
    if (i) {} // ok
}

// A type application whose expansion was rolled back with a failed speculative branch
// is expanded again in the next branch.
type Bad<X> = X['missing'] | null;
type W<Z> = Z & Z;
function f<T extends {}>(m: W<Bad<T>>) {
  const r = match (m) { 1 => 1 }; // error: both branches fail on `Bad<T>`, `1` is unused
}
type Wrap<X> = X | null;
type BadWrap<X> = Wrap<number> | X['missing'];
type W2<A, B> = A & B;
function g<T extends {}>(m: W2<BadWrap<T>, Wrap<number>>) {
  const r = match (m) { 1 => 1 }; // error: `null` and `number` are not checked
}
