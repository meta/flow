// @flow
export type A = {a: number} | {b: number};
export declare const u: A;
export declare const m: ?{c: number};
export declare function Poly<T, U>(): {...T, ...U, ...{baz: number}};
export type Spread2<T, U> = {...T, ...U, ...{}};
export declare const polyFn: <T>(x: T) => {...T, ...T, ...{}};
export type PolyDefaultFn = <T = A, U = A>(x: T) => {p: {...T, ...U, ...{c: number}}};
