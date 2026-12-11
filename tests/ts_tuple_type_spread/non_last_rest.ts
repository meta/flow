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

// Readonly, Partial, Required, nested spreads, and destructuring (ObjKitT / ArrRestT / ResolveSpreadT)
type RoMid = readonly [boolean, ...string[], number];
type RoLead = readonly [...string[], number];
type Nested = [...[boolean, ...string[], number], symbol];
declare const sym: symbol;
declare const roMid: RoMid;
declare const roLead: RoLead;
declare const nested: Nested;
{
  const ok1: RoMid = [true, 'a', 1]; // OK
  const ok2: RoMid = mid; // OK
  const ok3: Nested = [true, 1, sym]; // OK
  const ok4: Nested = [true, 'a', 1, sym]; // OK
  const ok5: [boolean, ...(string | number)[], symbol] = nested; // OK
  const ok6: ReadonlyArray<boolean | string | number> = roMid; // OK
  const ok7: ReadonlyArray<string | number> = roLead; // OK

  const badRoShort: RoMid = [true]; // ERROR: too few elements
  const badRoTail: RoMid = [true, 'a']; // ERROR: string ~> number
  const badRoToMut: Mid = roMid; // ERROR: readonly -> mutable
  const badRoToArr: Array<boolean | string | number> = roMid; // ERROR: readonly -> mutable array
  const badRoLeadToArr: Array<string | number> = roLead; // ERROR: readonly -> mutable array

  roMid[0] = true; // ERROR: readonly
  roMid[1] = 'hi'; // ERROR: readonly
  roLead[0] = 'hi'; // ERROR: readonly

  const [d0, ...drest1] = mid;
  const d0Ok: boolean = d0; // OK
  const drest1Ok: [...string[], number] = drest1; // OK
  const [d1a, d1b, ...drest2] = mid;
  const d1bOk: string | number = d1b; // OK
  const drest2Ok: Array<string | number> = drest2; // OK
  const drest2Bad: [...string[], number] = drest2; // ERROR

  const [r0, ...rrest1] = roMid;
  const rrest1Mut: [...string[], number] = rrest1; // OK: destructuring copies
  const rrest1Ro: readonly [...string[], number] = rrest1; // OK

  type P_Mid = Partial<Mid>;
  const pEmpty: P_Mid = []; // OK
  const pOne: P_Mid = [true]; // OK
  const pTwo: P_Mid = [true, 1]; // OK
  const pThree: P_Mid = [true, 'a', 1]; // OK

  type P_Lead = Partial<Lead>;
  const plEmpty: P_Lead = []; // OK
  const plMix: P_Lead = ['a', 1, undefined]; // OK
  const plBad: P_Lead = [true]; // ERROR

  const rpBad: Required<Partial<Mid>> = [true, undefined]; // ERROR
}

type Req = Required<[boolean, ...(string | undefined)[], number]>;
declare const req: Req;
{
  const reqOk: Mid = req; // OK
  const reqBad: Req = [true, undefined, 1]; // ERROR
}

function nestedReadonlyVariadic<B extends readonly string[], A extends readonly [boolean, ...B]>(
  x: [...A, number],
  roX: readonly [...A, number],
) {
  const h1: [boolean, ...string[], number] = x; // OK
  const h2: readonly [boolean, ...string[], number] = roX; // OK
  const h3Bad: [boolean, ...string[], number] = roX; // ERROR
}

// Spread array literals, tuple-context hints, spread calls, fixed-tuple leading spreads, and `...any`
declare const roStrArr: readonly string[];
declare const tfs: Transform[];
declare const srcs: Source[];
declare const cond: boolean;
declare const anyVal: any;
declare function twoPos(a: number, b: boolean, ...rest: [...string[], symbol]): void;
declare function fLeadAny(...args: [...string[], number]): void;
function wrapMid<T extends Mid>(x: T): T { return x; }
{
  const okSpread1: Mid = [true, ...strArr, 1]; // OK
  const okSpread2: Mid = [true, ...roStrArr, 1]; // OK
  const badSpreadShort: Mid = [true, ...strArr]; // ERROR: missing trailing number
  const badSpreadTail: Mid = [true, ...strArr, 'x']; // ERROR: string ~> number

  const nestedArr: [[...string[], number], boolean] = [[...strArr, 2], true]; // OK
  const ternArr: [...string[], number] = cond ? [...strArr, 1] : [...strArr, 2]; // OK
  const wrapped: Mid = wrapMid([true, ...strArr, 1]); // OK

  const f4: (...args: Mid) => void = fnRest; // OK
  const f5: (...args: [boolean, ...string[], string]) => void = fnRest; // ERROR: number ~> string

  fsPull(...tfs, { signal: 'a' });
  fsPull(...tfs); // ERROR
  iterPull(src, ...tfs, { signal: 'a' });
  const srcOnly: [Source] = [src];
  iterPull(...srcOnly, ...tfs, { signal: 'a' });
  merge(...srcs, { signal: 'a' });
  const ab: [number, boolean] = [1, true];
  twoPos(...ab, ...strArr, sym); // OK
  fLeadAny(...anyVal); // OK
  fLeadAny(...anyVal, 1); // OK
  fLeadAny(...anyVal, 'bad'); // ERROR
}

// Call arity and contextual callback typing (overloads, function rest + trailing function, @types/node pipeline/pipeTo)
interface ErrnoException extends Error { code?: string; }
interface WritableStream { readonly kind: 'writable'; }
interface PipelineOptions { signal?: string; end?: boolean; }
interface PipelineSource<T> { readonly src: T; }
interface PipelineTransform<S, D> { readonly from: S; readonly to: D; }
interface PipelineDestination<S, P> { readonly dest: S; readonly out: P; }

declare function streamPipeline(
  ...streams: [
    ...[PipelineSource<any>, ...PipelineTransform<any, any>[], PipelineDestination<any, any>],
    callback: (err: ErrnoException | null) => void,
  ]
): WritableStream;
declare function pipeTo(...args: [...transforms: Transform[], writer: PartialWriter]): Promise<void>;
declare function pipeTo(...args: [...transforms: Transform[], writer: PartialWriter, options: PipeToOptions]): Promise<void>;
declare function pipeToSync(...args: [...transforms: Transform[], writer: PartialWriter]): void;
declare function pipeToSync(...args: [...transforms: Transform[], writer: PartialWriter, options: PipeToOptions]): void;
declare function promisePipeline(
  streams: readonly [PipelineSource<any>, ...PipelineTransform<any, any>[], PipelineDestination<any, any>],
  options?: PipelineOptions,
): Promise<void>;
declare function promisePipeline(
  ...streams: [PipelineSource<any>, ...PipelineTransform<any, any>[], PipelineDestination<any, any>]
): Promise<void>;
declare function promisePipeline(
  ...streams: [PipelineSource<any>, ...PipelineTransform<any, any>[], PipelineDestination<any, any>, options: PipelineOptions]
): Promise<void>;

declare function pipeTwoCbs(...args: [...fns: Array<(x: number) => void>, last: (y: string) => void]): void;
declare function midCb(
  ...args: [first: (a: boolean) => void, ...mids: Array<(b: number) => void>, last: (c: string) => void]
): void;

declare const writer: PartialWriter;
declare const pSrc: PipelineSource<string>;
declare const pTf: PipelineTransform<string, string>;
declare const pTfs: PipelineTransform<string, string>[];
declare const pDest: PipelineDestination<string, void>;

streamPipeline(pSrc, pDest, (err) => { const e: ErrnoException | null = err; });
streamPipeline(pSrc, pTf, pTf, pDest, (err) => { const e: ErrnoException | null = err; });
streamPipeline(pSrc, ...pTfs, pDest, (err) => { const e: ErrnoException | null = err; });
pipeTo(writer);
pipeTo(tf, tf, writer);
pipeTo(tf, writer, { preventClose: true });
pipeTo(...tfs, writer);
pipeTo(...tfs, writer, { preventClose: true });
pipeToSync(writer);
pipeToSync(tf, writer);
pipeToSync(tf, tf, writer, { preventClose: false });
promisePipeline([pSrc, pDest]);
promisePipeline([pSrc, pTf, pDest], { end: true });
promisePipeline([pSrc, ...pTfs, pDest]);
promisePipeline(pSrc, pDest);
promisePipeline(pSrc, pTf, pDest);
promisePipeline(pSrc, pTf, pDest, { signal: 'a' });
promisePipeline(pSrc, ...pTfs, pDest);

pipeTwoCbs(
  (x) => { const n: number = x; }, // OK
  (y) => { const s: string = y; }, // OK
);
midCb(
  (a) => { const ok: boolean = a; }, // OK
  (b) => { const ok: number = b; }, // OK
  (c) => { const ok: string = c; }, // OK
);

// Trailing `void` after a rest is required (not trimmed in overload arity or contextual hints)
declare function fVoidTailOv(...args: [...string[], cb: (x: number) => void, extra: void]): number;
declare function fVoidTailOv(cb: (x: string) => void): string;
{
  const r1: string = fVoidTailOv((x) => { const s: string = x; }); // OK: picks 1-arg overload
  const r2: number = fVoidTailOv((x) => { const n: number = x; }, undefined); // OK: picks rest overload
  const r3: number = fVoidTailOv('a', (x) => { const n: number = x; }, undefined); // OK
}

streamPipeline(pSrc, pDest); // ERROR
streamPipeline(pSrc, (err: ErrnoException | null) => {}); // ERROR
streamPipeline(pSrc, pTf, pDest, 'not-a-cb'); // ERROR
pipeTo(); // ERROR
pipeTo(tf); // ERROR
promisePipeline([pSrc]); // ERROR
promisePipeline([pSrc, pTf]); // ERROR
promisePipeline(pSrc); // ERROR
promisePipeline(pSrc, pTf); // ERROR

// Middle and trailing spread reversal (conditional `infer` and rest parameter slicing)
type Last<T extends unknown[]> = T extends [...unknown[], infer L] ? L : never;
type Init<T extends unknown[]> = T extends [...infer I, unknown] ? I : never;
type Tail<T extends unknown[]> = T extends [unknown, ...infer R] ? R : never;
type Middle4<T extends unknown[]> = T extends [unknown, ...infer M, unknown] ? M : never;
type RoInit<T extends readonly unknown[]> = T extends readonly [...infer I, unknown] ? I : never;
type Mid4 = [boolean, ...string[], number, symbol];
declare const m4: Middle4<Mid4>;
declare const tMid: Tail<Mid>;
declare const roInit: RoInit<RoMid>;
{
  const lastOk: Last<Mid> = 1; // OK
  const lastBad: Last<Mid> = 'a'; // ERROR
  const initOk: Init<Mid> = [true, 'a', 'b']; // OK
  const initBad: Init<Mid> = [true, 1]; // ERROR
  const m4Ok0: string | number = m4[0]; // OK
  const m4Ok1: string | number = m4[1]; // OK
  const m4Bad: boolean = m4[0]; // ERROR
  const tMidOk: [...string[], number] = tMid; // OK
  const tMidBad: [...number[], number] = tMid; // ERROR
  const roInitOk: [boolean, ...string[]] = roInit; // OK

  const fRest: (...args: [boolean, ...number[], string]) => void = (a, ...rest) => {
    const ok: [...number[], string] = rest; // OK
  };
}

// Generic inference for generalized tuple rest params (including spread calls and constructors)
declare function genPipe<T>(...args: [...T[], (x: T) => void]): T;
declare function genPipe2<T, R>(...args: [...T[], (x: T) => R]): R;
declare function genMiddle<A, B, C>(...args: [A, ...B[], C]): [A, B, C];
declare function roPipe<T>(...args: readonly [...T[], (x: T) => void]): T;
declare class GenC<T> { constructor(...args: [...T[], (x: T) => void]); }
{
  const gp1: number = genPipe(1, 2, (x) => {
    const n: number = x; // OK
    const bad: string = x; // ERROR
  });
  const gp2 = genPipe('a', ...strArr, (x) => {
    const s: string = x; // OK
  });
  const gp2Ok: string = gp2; // OK
  const gp3: string = genPipe2(1, ...[2, 3], (x) => x.toFixed()); // OK
  const gmOk: [boolean, string, number] = genMiddle(true, ...strArr, 1); // OK
  const roP1: string = roPipe('a', 'b', (x) => { const s: string = x; }); // OK
  const roP2: string = roPipe('a', ...strArr, (x) => { const s: string = x; }); // OK
  new GenC('a', ...strArr, (x) => { const s: string = x; }); // OK
}
