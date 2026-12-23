// A recursive conditional type that applies the same type destructor again to
// its own result at each level of recursion.

type Count<T, D extends ReadonlyArray<unknown> = []> =
  T extends [infer _H, ...infer R] ? Count<R, [...D, unknown]> : D['length'];

declare const c1: Count<[1]>;
c1 as 1; // ok
declare const c2: Count<[1, 2]>;
c2 as 2; // ok
declare const c3: Count<[1, 2, 3]>;
c3 as 3; // ok
declare const c4: Count<[1, 2, 3, 4]>;
c4 as 4; // ok
declare const c5: Count<[1, 2, 3, 4, 5]>;
c5 as 5; // ok

type TupleDrop<
  T,
  N extends number,
  Dropped extends ReadonlyArray<unknown> = [],
> = Dropped['length'] extends N
  ? T
  : T extends [infer _Head, ...infer Rest]
    ? TupleDrop<Rest, N, [...Dropped, unknown]>
    : [];

declare function f4(a: number, b: number, c: number, d: number): number;
declare const d2: TupleDrop<Parameters<typeof f4>, 2>;
d2 as [c: number, d: number]; // ok
declare const d3: TupleDrop<Parameters<typeof f4>, 3>;
d3 as [d: number]; // ok
