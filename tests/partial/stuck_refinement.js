// A stuck evaluation is refined through its upper bound, like a type parameter: `mixed` when it
// has none.
function f<T extends {a: string} | (() => void)>(x: Partial<T>, y: Partial<T>): Partial<T> {
  x.a; // error: `a` is missing in `Partial<T>`
  if (typeof x === 'object') {
    x.a; // error: `x` may be `null`
    const o = {p: x};
    o.p = y; // error: `y` may not be an object
    return x;
  }
  if (typeof x === 'string') {
    x as string;
  }
  return x;
}
