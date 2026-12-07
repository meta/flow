/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow
 */

// An inexact tuple type cannot spread a type of unknown length known only through its bound,
// whether the bound is an array type or a union of them.
function inexactUnion<A extends Array<number> | Array<string>>(
  x: [...A, ...], // ERROR
): ReadonlyArray<unknown> {
  return x;
}
function inexactArray<A extends Array<number>>(
  x: [...A, ...], // ERROR
): ReadonlyArray<unknown> {
  return x;
}
