/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Concrete non-last (leading and middle) array spreads in TypeScript tuple types.

export type Lead = [...string[], number];
type Mid = [boolean, ...string[], number];
type Labeled = [...transforms: string[], options: number];
type MultiRest<A extends unknown[], B extends unknown[]> = [boolean, ...A, 1, ...B, symbol];
type MultiRestInst = MultiRest<string[], number[]>;

declare const mid: Mid;
declare const lead: Lead;
declare const labeled: Labeled;
declare const multiRest: MultiRestInst;

// Generalized-to-generalized and array subtyping
{
  const ok1: [boolean, ...(string | number)[], number] = mid; // OK
  const ok2: [...(boolean | string)[], number] = mid; // OK
  const ok3: [boolean, ...string[], number | boolean] = mid; // OK
  const ok4: Lead = labeled; // OK
  const ok5: [boolean, ...(string | 1 | number)[], symbol] = multiRest; // OK
  const ok6: Array<boolean | string | number> = mid; // OK
  const ok7: ReadonlyArray<string | number> = lead; // OK
  const ok8: [boolean, ...(string | number)[]] = mid; // OK

  const bad1: [boolean, ...(string | 1)[], symbol] = multiRest; // ERROR: number ~> string | 1
  const bad2: [boolean, ...(string | 1 | number)[], string] = multiRest; // ERROR: symbol ~> string
  const bad3: [boolean, ...string[], string, number] = mid; // ERROR
  const bad4: [boolean, string | number, ...(string | number)[]] = mid; // ERROR
}

// Indexing, writes, and length
{
  const i0: boolean = mid[0]; // OK
  const i1: string | number = mid[1]; // OK
  const i1Bad: string = mid[1]; // ERROR: number ~> string
  const l0: string | number = lead[0]; // OK
  const l0Bad: string = lead[0]; // ERROR: number ~> string
  const len: number = mid.length; // OK
  const lenBad: 2 = mid.length; // ERROR: number ~> 2

  mid[0] = true; // OK
  mid[1] = 'hi'; // OK
  mid[1] = 42; // OK
  mid[1] = true; // ERROR: boolean ~> string | number
}

// Required after optional across rest (TS1257)
type ReqAfterOpt = [boolean?, ...string[], number]; // ERROR
