/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow
 */

// The same in Flow syntax.

type Listener<A extends ReadonlyArray<unknown>> = (...args: [...A, string]) => void;

export function call<A extends ReadonlyArray<unknown>>(l: Listener<A>, ...a: A) {
  l(...a, 'e'); // OK
}
export function fwd<A extends ReadonlyArray<unknown>>(l: Listener<A>): Listener<A> {
  return (...args) => l(...args); // OK
}
export function same<A extends ReadonlyArray<unknown>>(
  f: (...a: [...A, number]) => void,
): (...a: [...A, number]) => void {
  return f; // OK
}
export function spreadTuple<A extends ReadonlyArray<unknown>>(
  f: (...a: [...A, string]) => void,
  args: [...A, string],
) {
  f(...args); // OK
}
export function lit<A extends ReadonlyArray<unknown>>(a: A): [...A, number] {
  const x: [...A, number] = [...a, 0]; // OK
  return x;
}
export function noTupleContext<A extends Array<number>>(a: A, id: <S>(s: S) => S) {
  let x = [...a, 1];
  x = [2]; // OK: an array outside a tuple context
  id([...a, 1]).push(2); // OK
}

export function callBad<A extends ReadonlyArray<unknown>>(l: Listener<A>, ...a: A) {
  l(...a, 1); // ERROR
}
export function sameBad<A extends ReadonlyArray<unknown>>(
  f: (...a: [...A, number]) => void,
): (...a: [...A, string]) => void {
  return f; // ERROR
}
