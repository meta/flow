// @flow

export type Handler<T> = (value: T, prev: typeof value) => void;
declare export function f1(x: number, y: typeof x): void;
declare export function f2(x: {f: number}): typeof x.f;
declare export function f3(x: number, cb: (y: typeof x) => void): void;
export type F4 = (x: number, ...y: Array<typeof x>) => typeof y;
declare export function f5<T>(x: {v: T}, y: typeof x.v): typeof x.v;

declare const h: Handler<number>;
h(1, 2); // ok
h(1, 'a'); // error
f1(1, 2); // ok
f1(1, 'a'); // error
f2({f: 1}) as number; // ok
f2({f: 1}) as string; // error
f3(1, y => {
  y as number; // ok
  y as string; // error
});
declare const f4: F4;
f4(1, 2) as Array<number>; // ok
f4(1, 'a'); // error
f5({v: 1}, 2) as number; // ok
f5({v: 1}, 'a') as number; // error

// The parameter `g`, not the outer `g`.
const g = true;
declare export function f6(g: string, cb: (t: typeof g) => void): void;
f6('', t => {
  t as string; // ok
  t as boolean; // error
});

// `typeof x` is the parameter, not the variable being declared.
const x: (x: number, y: typeof x) => void = (a, b) => {};
x(1, 2); // ok
x(1, 'a'); // error

// Only the parameters before a type are in scope for `typeof` in it, so the `this` parameter
// reads the outer `s`. tsc also puts later parameters in scope; Flow does not support that.
const s: number = 1;
declare export function f7(this: typeof s, s: string): void;
f7 as (this: number, s: string) => void; // ok
f7 as (this: string, s: string) => void; // error

// The inner `T` shadows the type of `y`.
declare export function f8<T>(y: T, cb: <T>(z: T, w: typeof y) => void): void; // error
declare export function f12<T, U extends T>(x: T, u: U): <T extends U>(y: T, z: typeof x) => void; // error

// A distributive conditional type substitutes the type of `x` like the rest of `T`.
declare export function f9<T>(x: T, c: T extends string ? typeof x : empty): void;
f9<string>('a', 1); // error

// The `this` parameter of the inner function type reads the outer `x` (tsc: the inner `x`).
declare export function f10(x: number, f: (this: typeof x, x: string) => void): void;
f10(1, function (this: number, x: string) {}); // ok
f10(1, function (this: string, x: string) {}); // error

// A label is in scope in the bounds of the type parameters after it, as in tsc.
declare export function f11(z: number, cb: <U extends typeof z>(u: U) => U): void;
f11(1, <U extends number>(u: U): U => u); // ok
f11(1, <U extends string>(u: U): U => u); // error

// An inner `T` bounded by the outer `T` is still another type parameter.
declare export function f13<T>(x: T, cb: <T extends T>(t: T) => typeof x): void; // error

// Two parameters of a function type cannot share a name, as in tsc.
export type F14 = (_: number, _: string) => void; // error
