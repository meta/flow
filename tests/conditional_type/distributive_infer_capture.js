// A member of a distributive conditional type can refer to a type parameter named like one of its
// `infer` types. The two stay distinct in the extends type and the true branch.
{
  type Rest<A extends ReadonlyArray<unknown>> =
    A extends Readonly<[unknown, ...infer Tail]> ? [A, Tail] : [];

  function f<Tail extends Readonly<[string, number]>>(t: Tail): void {
    const r: Rest<Tail> = [t, [1]]; // ok
    r[0] as Tail; // ok
    r[1] as Tail; // error: ReadonlyArray<unknown> ~> Tail
  }

  function g<T extends Readonly<[string, number]>>(t: T): void {
    const r: Rest<T> = [t, [1]]; // ok
    r[0] as T; // ok
    r[1] as T; // error: ReadonlyArray<unknown> ~> T
  }
}

// A recursive conditional type that refers to its distributive type parameter in the true branch
// and recurses on its own `infer` type.
{
  type Elems<T extends ReadonlyArray<unknown>> = T;
  type Recur<T> = T extends [unknown, ...infer Rest] ? [T[0], ...Recur<Rest>] : [];
  type RecurOfGeneric<T> = Elems<Recur<T>>; // ok
}
