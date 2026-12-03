/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// A method whose rest param is a union of tuples is compared with the other
// method's remaining params as a tuple, like TypeScript's lib `Iterator#next`.

interface Next<TNext> {
  next(...[value]: [] | [TNext]): void;
}
declare abstract class OptionalNext<TNext> {
  abstract next(value?: TNext): void;
}
function generic<TNext>(c: OptionalNext<TNext>): Next<TNext> {
  return c; // OK
}

interface Upper {
  m(...args: [] | [string]): void;
}
declare const optional: {m(value?: string): void};
optional as Upper; // OK
declare const required: {m(value: string): void};
required as Upper; // OK: method params are bivariant
declare const wrong: {m(value?: number): void};
wrong as Upper; // ERROR

interface OptionalUpper {
  m(value?: string): void;
}
declare const restUnion: {m(...args: [] | [string]): void};
restUnion as OptionalUpper; // OK
declare const wrongRestUnion: {m(...args: [] | [number]): void};
wrongRestUnion as OptionalUpper; // ERROR
