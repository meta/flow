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

// Concrete tuples, array literals, and generic-bound expansion into leading/middle rest tuples
declare const strArr: string[];
declare const pair: [boolean, number];
declare const triple: [boolean, string, number];
declare const tripleBad: [boolean, number, number];
{
  const ok1: Mid = [true, 1]; // OK
  const ok2: Mid = [true, 'a', 'b', 1]; // OK
  const ok3: Mid = pair; // OK
  const ok4: Mid = triple; // OK
  const ok5: Labeled = [1]; // OK
  const ok6: Labeled = ['a', 'b', 1]; // OK

  const badShort: Mid = [true]; // ERROR: too few elements
  const badTail: Mid = [true, 'a']; // ERROR: string ~> number
  const badHead: Mid = [1, 2]; // ERROR: number ~> boolean
  const badMiddle: Mid = [true, 1, 2]; // ERROR: number ~> string
  const badTuple: Mid = tripleBad; // ERROR: number ~> string
  const badArray: Lead = strArr; // ERROR: non-literal array
}

function genericSubtyping<
  S extends readonly string[],
  M extends string[],
  P extends [boolean, ...string[]],
>(sLead: [...S, number], pMid: [...P, number], mLead: [...M, number]) {
  const ok1: Lead = sLead; // OK
  const ok2: Mid = pMid; // OK
  const ok3: Lead = mLead; // OK
  const badRev: [...M, number] = lead; // ERROR: concrete rest ~> variadic
}

function nestedVariadic<B extends readonly string[], A extends [boolean, ...B]>(x: [...A, number]) {
  const ok: [boolean, ...string[], number] = x; // OK
  const bad: [boolean, ...number[], number] = x; // ERROR
}

// Function subtyping with leading/middle rest params
declare const fnRest: (...args: Mid) => void;
{
  const f1: (a: boolean, b: number) => void = fnRest; // OK
  const f2: (a: boolean, b: string, c: number) => void = fnRest; // OK
  const f3: (a: boolean) => void = fnRest; // ERROR: too few params
}

// @types/node@26.6.11 tuple array spread signatures (non-spread calls)
interface ByteReadableStream { readonly kind: 'byte-readable'; }
interface Duplex { readonly kind: 'duplex'; }
interface Transform { readonly kind: 'transform'; }
interface Source { readonly kind: 'source'; }
interface PartialWriter { readonly kind: 'writer'; }
interface PullOptions { readonly signal: string; }
interface PushStreamOptions { highWaterMark: number; }
interface PipeToOptions { preventClose: boolean; }
interface MergeOptions { signal: string; }
interface ComposeSource<T> { readonly csrc: T; }
interface ComposeTransform<S, D> { readonly cfrom: S; readonly cto: D; }
interface ComposeDestination<S> { readonly cdest: S; }

declare function fsPull(...args: [...transforms: Transform[], options: PullOptions]): ByteReadableStream;
declare function compose(
  ...streams: [ComposeSource<any>, ...ComposeTransform<any, any>[], ComposeDestination<any>]
): Duplex;
declare function push(...args: [...transforms: Transform[], options: PushStreamOptions]): void;
declare function iterPull(source: Source, ...args: [...transforms: Transform[], options: PullOptions]): ByteReadableStream;
declare function merge(...args: [...sources: Source[], options: MergeOptions]): ByteReadableStream;

declare const tf: Transform;
declare const src: Source;
declare const cSrc: ComposeSource<string>;
declare const cTf: ComposeTransform<string, string>;
declare const cDest: ComposeDestination<string>;

fsPull({ signal: 'a' });
fsPull(tf, { signal: 'a' });
fsPull(tf, tf, { signal: 'a' });
compose(cSrc, cDest);
compose(cSrc, cTf, cTf, cDest);
push({ highWaterMark: 16 });
push(tf, tf, { highWaterMark: 16 });
iterPull(src, { signal: 'a' });
iterPull(src, tf, tf, { signal: 'a' });
merge({ signal: 'a' });
merge(src, src, { signal: 'a' });

fsPull(); // ERROR
fsPull(tf); // ERROR
compose(cSrc); // ERROR
compose(cSrc, cTf); // ERROR
iterPull(src); // ERROR
iterPull(tf, { signal: 'a' }); // ERROR
