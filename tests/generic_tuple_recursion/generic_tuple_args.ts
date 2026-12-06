/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Argument lists, rest parameters and array literals with a spread of a type known only through its
// bound are generic tuple types, as in TypeScript. Each line has TypeScript's verdict.

type Listener<A extends unknown[]> = (...args: [...A, string]) => void;

export function call<A extends unknown[]>(l: Listener<A>, ...a: A) {
  l(...a, 'e'); // OK
}
export function fwd<A extends unknown[]>(l: Listener<A>): Listener<A> {
  return (...args) => l(...args); // OK
}
export function lit<A extends unknown[]>(a: A): [...A, string] {
  return [...a, 's']; // OK
}
export function same<A extends unknown[]>(
  f: (...a: [...A, number]) => void,
): (...a: [...A, number]) => void {
  return f; // OK
}
export function spreadTuple<A extends unknown[]>(
  f: (...a: [...A, string]) => void,
  args: [...A, string],
) {
  f(...args); // OK
}
export function noTupleContext<A extends number[]>(a: A, id: <S>(s: S) => S) {
  let x = [...a, 1];
  x = [2]; // OK: an array outside a tuple context
  id([...a, 1]).push(2); // OK
}

export function callBad<A extends unknown[]>(l: Listener<A>, ...a: A) {
  l(...a, 1); // ERROR
}
export function litBad<A extends unknown[]>(a: A): [...A, string] {
  return [...a, 1]; // ERROR
}
export function sameBad<A extends unknown[]>(
  f: (...a: [...A, number]) => void,
): (...a: [...A, string]) => void {
  return f; // ERROR
}

declare function first<T>(xs: [T, ...unknown[]]): T;
export function inferFromLiteral<A extends number[]>(a: A): number {
  return first([1, ...a]); // OK
}
export function fixedLength<B extends [number, string]>(b: B): [number, string, number] {
  return [...b, 1]; // OK
}
