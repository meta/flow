//@flow

declare opaque type A;
declare opaque type B;
declare opaque type C;

function f1<X extends A & B, Y extends X & C>(x: X, y: Y) {
  x as A & B;
  x as A;
  x as X;
  y as X;
  x as A & B & C; // nope
}

function f2<X extends {readonly a: number, ...} & {readonly b: string, ...}>(x: X) {
  x as X & {readonly a: number, ...};
  x as X & {readonly c: number, ...}; // nope
}

declare class K { k: number }
declare opaque type D: K & {readonly a: number, ...};

function f3<X extends K & {readonly a: number, ...}>(
  xs: {[key: X]: number},
  x: X,
  ds: {[key: D]: number},
  d: D,
) {
  xs[x];
  ds[d];
}

type AB = {a: number, b: string};

function f4<
  O extends AB,
  K extends keyof O & string,
  P extends keyof AB & 'a',
  Q extends keyof O & keyof {b: string, c: boolean},
  R extends ('a' | 'b') & string,
>(o: O, ab: AB, k: K, p: P, q: Q, r: R) {
  o[k] as number | string;
  ab[p] as number;
  ab[p] as string; // error: `number` is not `string`
  o[q] as string;
  o[q] as number; // error: `string` is not `number`
  ab[r] as number | string;
}

function f5<
  K extends string,
  V,
  T extends {readonly [key: string]: unknown} & {readonly [key: K]: V, ...},
>(t: T) {
  const u = {...t};
  u as T;
}
