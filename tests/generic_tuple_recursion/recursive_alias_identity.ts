/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// A type alias applied to the same type parameter is one instantiation; a type parameter with
// another bound or under `NoInfer` is another type argument.

type Box<T> = {v: T};

type Narrowed<T> = T extends string ? Box<T> : never;
export function narrowed<X>(p: Narrowed<X>, q: Box<X>): string {
  const s: string = p.v; // OK
  return q.v; // ERROR
}

declare function noInfer<T>(x: Box<T>, y: Box<NoInfer<T>>): T;
noInfer({v: 1}, {v: 'a'}); // ERROR

// OK, as in tsc, whose constraint of `D2<X>` is `[] | [0]`, although `D2<[1]>` is `[1]`.
type D2<T> = T extends [infer H, ...infer R]
  ? H extends 1 ? [1, ...Readonly<D2<R>>] : [0, ...Readonly<D2<R>>]
  : [];
export function d2<X>(x: D2<X>): ReadonlyArray<0> { return x; }
