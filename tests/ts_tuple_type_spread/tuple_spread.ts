/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// In a tuple type written in TypeScript, as in TypeScript, a spread of unknown length and the
// spreads of unknown length and optional elements after it are one rest element of their union.
type Concat<A extends ReadonlyArray<unknown>, B extends ReadonlyArray<unknown>> = [...A, ...B];
declare const arrays: Concat<Array<string>, ReadonlyArray<number>>;
const arraysOk: Array<string | number> = arrays; // OK
const arraysBad: Array<string> = arrays; // ERROR: number ~> string

type Middle<A extends ReadonlyArray<unknown>, B extends ReadonlyArray<unknown>> = [boolean, ...A, 1, ...B];
declare const middle: Middle<Array<string>, Array<number>>;
const middleOk: [boolean, ...Array<string | number>] = middle; // OK
const middleBad: [boolean, ...Array<string | 1>] = middle; // ERROR: number ~> string | 1

type OptionalAfter<A extends ReadonlyArray<unknown>> = [...A, boolean?];
declare const optionalAfter: OptionalAfter<Array<string>>;
const optionalAfterOk: Array<string | boolean | undefined> = optionalAfter; // OK

type Elems<T extends ReadonlyArray<unknown>> = T;

// Spreads of type parameters are not merged, since what they are is not known yet.
type ConcatOfGenerics<A extends ReadonlyArray<string>, B extends ReadonlyArray<number>> = Elems<[...A, ...B]>; // OK
function concatOfGenerics<A extends unknown[], B extends unknown[]>(): [...A, ...B] {
  return ['x']; // ERROR
}
function arrayThenGeneric<A extends unknown[]>(): [...string[], ...A] {
  return ['x']; // ERROR
}
function genericThenArray<A extends unknown[]>(): [...A, ...string[]] {
  return ['x']; // ERROR
}

// The rest element of a tuple type with no other elements is a TypeScript array, as the tuple type is.
export type Collapsed = Concat<Array<string>, Array<number>>;

// Leading rest elements from instantiating a spread with an array before required elements.
type Leading<A extends ReadonlyArray<unknown>> = [...A, boolean];
declare const leading: Leading<Array<string>>;
const leadingOk1: [...string[], boolean] = leading; // OK
const leadingOk2: ReadonlyArray<string | boolean> = leading; // OK
const leadingBad1: [...number[], boolean] = leading; // ERROR: string ~> number
const leadingBad2: [...string[], number] = leading; // ERROR: boolean ~> number
const leadingLitOk: Leading<Array<string>> = ['a', 'b', true]; // OK
const leadingLitShort: Leading<Array<string>> = []; // ERROR
const leadingLitWrongTail: Leading<Array<string>> = ['a', 'b']; // ERROR

type LeadingFromTuple<A extends ReadonlyArray<unknown>> = [...A, ...[boolean]];
declare const leadingFromTuple: LeadingFromTuple<Array<string>>;
const leadingFromTupleOk: [...string[], boolean] = leadingFromTuple; // OK
const leadingFromTupleBad: [...string[], number] = leadingFromTuple; // ERROR: boolean ~> number
