/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// A spread of a type parameter bounded by an array of unknown length is a variadic element at every
// position of a tuple type, as in TypeScript. Each line has TypeScript's verdict.

export function last<A extends ReadonlyArray<number>>(x: [string, ...A]) {
  const r: ReadonlyArray<string | number> = x; // OK
  const s: ReadonlyArray<string> = x; // ERROR
  const n: number = x.length; // OK
  x[1] = 5; // OK: a spread copies, so the rest is writable
}

// A bound with known elements: a fixed-length tuple is spread, a tuple with a rest element is kept
// and its elements are known.
export function fixed<A extends [number, boolean]>(x: [string, ...A]): [string, number, boolean] {
  return x; // OK
}
export function known<A extends [number, ...string[]]>(x: [boolean, ...A]): [boolean, number, ...string[]] {
  return x; // OK
}
export function knownBad<A extends [number, ...string[]]>(): [boolean, ...A] {
  return [true, 1]; // ERROR
}

// A rest parameter of a type parameter's type receives the generic tuple of the arguments.
export function call<A extends number[]>(f: (n: number, ...args: A) => void, ...a: A) {
  f(1, ...a); // OK
  f(1, ...a, 2); // ERROR
}

// Into an array type, as a tuple type does.
export function arrays<S extends ReadonlyArray<number>>(x: [...S, string]) {
  const a: Array<number | string> = x; // OK
  const b: ReadonlyArray<number> = x; // ERROR
}

// A bound that is not spreadable is an error wherever the spread is.
export function notArrayFirst<A extends number>(
  x: [...A, string], // ERROR
): ReadonlyArray<unknown> {
  return x;
}
export function notArrayLast<A extends number>(
  x: [string, ...A], // ERROR
): ReadonlyArray<unknown> {
  return x;
}
