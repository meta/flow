//@flow

import type {SuperPair} from './opaque_super';

// Issue #7222 (@lexi-lambda): unannotated array literals are mutable arrays, not tuples
{
  const arr = ['1', 0];
  arr.sort();
  const x: string = arr[0]; // error: number ~> string
  const y: number = arr[1]; // error: string ~> number
  arr as [string, number]; // error: array literal has unknown arity
  const [a, b] = arr;
  a as string; // error: number ~> string
  b as number; // error: string ~> number
  a as string | number; // ok
  b as string | number; // ok
}

// Sound intersections with ReadonlyArray
{
  const c: [number, string] & ReadonlyArray<number | string> = [0, '']; // ok
  const d: ReadonlyArray<number | string> & [number, string] = [0, '']; // ok
  const f: {pair: [number, string] & ReadonlyArray<number | string>} = {
    pair: [0, ''],
  }; // ok
}

// Unions containing both tuple and mutable Array:
// speculate tuple branch first, fall back to mutable Array when tuple fails
{
  const u1: [number, string] | Array<number | string> = [0, '']; // ok (tuple)
  const u2: [number, string] | Array<number | string> = ['', 0]; // ok (falls back to Array)
  const u3: [number, string] | Array<boolean> = [true, false]; // ok (falls back to Array)
  const u4: [number, string] | Array<number> = [1, 2]; // ok (falls back to Array)
  const u5: [number, string] | Array<number | string> = [0, '', true]; // error: boolean
  const u6: [number] | Array<number> = []; // ok (falls back to Array)
  const u7: [] | Array<number> = []; // ok (tuple)
}

// Empty arrays
{
  const emptyMut = [];
  emptyMut.push(1);
  emptyMut[0] as number; // ok
  emptyMut[0] as string; // error

  const emptyNoHint = [];
  emptyNoHint as []; // error: not a tuple

  const emptyTup: [] = [];
  emptyTup as []; // ok
  emptyTup.push(1); // error: prop-missing on tuple

  const emptyGoodInter: [] & ReadonlyArray<number> = []; // ok
}

// Valid tuple contexts continue to infer tuples
{
  const t: [number, string] = [1, 'a'];
  t[0] as number; // ok
  t[1] as string; // ok
  t[0] as string; // error

  const rt: Readonly<[number, string]> = [1, 'a'];
  rt[0] as number; // ok

  const ac = [1, 'a'] as const;
  ac[0] as 1; // ok
  ac[1] as 'a'; // ok

  const nested: Array<[number, string]> = [
    [0, 'foo'],
    [1, 'bar'],
  ]; // ok

  const map = new Map([
    ['foo', 123],
    ['bar', 456],
  ]); // ok
  map as Map<string, number>; // ok

  // Unannotated destructuring has no tuple hint (matches TS)
  const [dx, dy] = [1, 'a'];
  dx as number; // error: string ~> number
  dy as string; // error: number ~> string
  dx as number | string; // ok
  dy as number | string; // ok

  // Annotated destructuring and destructuring assignment into typed targets get tuple context
  const [tx, ty]: [number, string] = [1, 'a'];
  tx as number; // ok
  ty as string; // ok
  let ax: number = 0;
  let ay: string = '';
  [ax, ay] = [1, 'a']; // ok
  [ax, ay] = ['a', 1]; // error
  let fnA: (x: number) => number = x => x;
  let fnB: (s: string) => string = s => s;
  [fnA, fnB] = [x => x + 1, y => y.toUpperCase()]; // ok

  // Conditional and logical expressions preserve tuple context
  declare const cond: boolean;
  const ct: [number, string] = cond ? [1, 'a'] : [2, 'b']; // ok
  declare const maybeTup: ?[number, string];
  const lt: [number, string] = maybeTup ?? [1, 'a']; // ok

  // Local opaque type wrapping a tuple preserves tuple context
  opaque type Pair = [number, string];
  const p: Pair = [1, 'a']; // ok
}

// Spreading unannotated array literals vs tuples
{
  const arr = [1, 2];
  const badSpread: [number, number] = [...arr]; // error: unknown arity

  const tup: [number, number] = [1, 2];
  const okSpread: [number, number] = [...tup]; // ok

  // Generic tuple spreads
  function prepend<A extends ReadonlyArray<unknown>>(a: A): [string, ...A] {
    return ['x', ...a]; // ok
  }

  // Elements and spreads after a spread in an array-of-tuples context preserve hints
  declare const basePairs: ReadonlyArray<[string, boolean]>;
  const afterSpread: ReadonlyArray<[string, boolean]> = [
    ...basePairs,
    ['extra', true],
  ]; // ok
  declare const flag1: boolean;
  declare const flag2: boolean;
  const multiSpread: ReadonlyArray<[string, number]> = [
    ...(flag1 ? [['a', 1]] : []),
    ...(flag2 ? [['b', 2]] : []),
  ]; // ok

  // Spread of .map(...) inside new Map([...]) preserves tuple element hint through Iterable/nullable
  declare const keys: Array<string>;
  const mapWithSpread = new Map([
    ['first', 0],
    ...keys.map(k => [`k_${k}`, k.length]),
  ]); // ok
  mapWithSpread as Map<string, number>; // ok

  // Conditional spread inside Promise.all preserves tuple branches [string] | [string, string]
  declare const p1: Promise<string>;
  declare const p2: Promise<string>;
  Promise.all([p1, ...(flag1 ? [p2] : [])]).then(rs => {
    rs[0] as string; // ok
    rs[1] as string; // error: [string] only has 1 element
  });
}

// Intersection containing tuple-or-array union, generic|Array union, cross-module opaque super
{
  const i1: ([number, string] | Array<number>) & Array<number> = [1, 2]; // ok
  const i2: ([number, string] | Array<number>) & ReadonlyArray<number> = [1, 2]; // ok

  function genericOrArray<T extends [number, number]>(_x: T) {
    const y: T | Array<number> = [1, 2]; // ok (falls back to Array<number>)
    y as T | Array<number>; // ok
  }

  const sp: SuperPair = [1, 'a']; // ok
  const spBad: SuperPair = ['a', 1]; // error
}

// Match expressions with array literals (no stack overflow; unsound intersection rejected)
{
  declare const c: boolean;
  const m1 = match (c) {
    true => [1],
    false => [2],
  };
  m1 as Array<number>; // ok
  m1 as [number]; // error

  const m2 = match (c) {
    true => {a: [1]},
    false => {a: [2]},
  };
  m2 as {a: Array<number>}; // ok

  const m3: [number, string] = match (c) {
    true => [1, 'a'],
    false => [2, 'b'],
  }; // ok
}

// Promise.all and apply (inferred from earlier checked argument)
{
  declare const pstr: Promise<string>;
  declare const pnum: Promise<number>;
  Promise.all([pstr, pnum, true]).then(([a, b, c]) => {
    a as string; // ok
    b as number; // ok
    c as boolean; // ok
    a as number; // error
  });

  declare function apply<Args extends ReadonlyArray<unknown>, Ret>(
    fn: (...args: Args) => Ret,
    args: Args,
  ): Ret;
  function noRest(x: 'hi', y: 123): true {
    return true;
  }
  apply(noRest, ['hi', 123]); // ok
  apply(noRest, ['hi', 456]); // error

  declare function freeze<const T>(x: T): T;
  const frozen = freeze({a: [1, 'x']});
  frozen as {readonly a: Readonly<[1, 'x']>}; // ok
  frozen as {readonly a: Readonly<[1, 'y']>}; // error

  // Nested <const T> must not poison unrelated or non-returned inner type params
  declare function outer<const T>(x: T): T;
  declare function inner1<U, V extends Array<number>>(a: U, b: V): U;
  outer(inner1(1, [1, 2])); // ok
  declare function inner2<T extends Array<number>>(x: T): number;
  outer(inner2([1, 2])); // ok
}

// Array.prototype.reduce & generic calls with leading unannotated callbacks
{
  declare const xs: Array<number>;
  const r1 = xs.reduce<[number, string]>((acc, x) => acc, [0, '']); // ok
  r1 as [number, string]; // ok
  const r2: [number, string] = xs.reduce((acc, x) => [acc[0] + x, acc[1]], [0, '']); // ok
  declare function g<T>(cb: (x: T) => T, init: T): T;
  const r3: [number, string] = g(x => x, [0, '']); // ok
}

// Overloaded functions mixing tuple and mutable Array parameter types
{
  declare function ov1(x: [number, string]): 1;
  declare function ov1(x: Array<number>): 2;
  const o1: 2 = ov1([1, 2]); // ok
  const o1t: 1 = ov1([1, 'a']); // ok

  declare function ov2(x: Array<number>): 1;
  declare function ov2(x: [number, string]): 2;
  const o2: 2 = ov2([1, 'a']); // ok
  const o2a: 1 = ov2([1, 2]); // ok

  declare function ov3(tag: number, x: Array<number>): 1;
  declare function ov3(tag: number, x: [number, string]): 2;
  const o3: 2 = ov3(0, [1, 'a']); // ok

  declare function ov4(x: number): 1;
  declare function ov4(x: []): 2;
  const o4: 2 = ov4([]); // ok
}

// Rest arguments (concrete, polymorphic, union-bounded, and multi-spread calls)
{
  function takesTuple(...args: [number, string]) {}
  takesTuple(1, 'a'); // ok
  takesTuple('a', 1); // error

  function takesArray(...args: Array<number>) {}
  takesArray(1, 2, 3); // ok

  function takesSound(...args: [number, string] & ReadonlyArray<number | string>) {}
  takesSound(1, 'a'); // ok

  declare function polyRest<T extends ReadonlyArray<unknown>>(...args: T): T;
  const pr = polyRest(1, 'a');
  pr[0] as number; // ok
  pr[1] as string; // ok
  pr[0] as string; // error

  declare function restUnion<T extends Array<number | string> | null>(...a: T): T;
  restUnion(1, 'a'); // ok

  declare const tup1: [number];
  function f3(a: number, b: string, c: boolean) {}
  f3(...tup1, ...['a', true]); // ok
  f3(...[1, ...['a']], ...[true]); // ok
}

// Contextual object getter
{
  const objGet: {readonly x: [number, string]} = {
    get x() {
      return [1, 'a'];
    },
  }; // ok
}

// React JSX children
{
  component TupleChildren(children: [number, string]) {
    return null;
  }
  <TupleChildren>{1}{'a'}</TupleChildren>; // ok
  <TupleChildren>{'a'}{1}</TupleChildren>; // error

  component MutArrayChildren(children: Array<number | string>) {
    return null;
  }
  <MutArrayChildren>{1}{'a'}</MutArrayChildren>; // ok

  component GoodChildren(children: [number, string] & ReadonlyArray<number | string>) {
    return null;
  }
  <GoodChildren>{1}{'a'}</GoodChildren>; // ok

  // Generic JSX children inferred from another prop
  component GenericChildren<T>(children: T, cb: (x: T) => void) {
    return null;
  }
  <GenericChildren cb={(x: [number, string]) => {}}>{1}{'a'}</GenericChildren>; // ok
  <GenericChildren cb={(x: [number, string]) => {}}>{'a'}{1}</GenericChildren>; // error
}

// Union branch order independence & no false tuple conversion
{
  declare function uo1<T extends {a: [string]} | {a: Array<number>}>(x: T): T;
  const u1 = uo1({a: [1, 2]});
  u1.a.push(3); // ok
  declare function uo2<T extends {a: Array<number>} | {a: [string]}>(x: T): T;
  const u2 = uo2({a: [1, 2]});
  u2.a.push(3); // ok
  declare function uf1<T extends [number, string] | Array<number>>(x: T): T;
  uf1([1, 2]).push(3); // ok
  declare function uf2<T extends Array<number> | []>(x: T): T;
  uf2([1, 2]).push(3); // ok
  declare function uf3<T extends Promise<[string, number]> | Array<number>>(x: T): T;
  uf3([1, 2]).push(3); // ok
  declare function uf4<T extends unknown | [number, string]>(x: T): T;
  uf4([1, 2]).push(3); // ok
  class Box<T> {
    v: T;
    constructor(v: T) {
      this.v = v;
    }
  }
  declare function sameBox<T>(a: Box<T>, b: Box<T>): T;
  sameBox(new Box([1, 'a']), new Box([2, 'b'])).push(3); // ok

  // Sound intersections
  declare const num: number;
  declare const str: string;
  interface IRO {
    readonly length: number;
  }
  const a7: [number, string] & IRO = [num, str]; // ok
  const emptyInvar: Array<number> & Array<number | string> = []; // error: array invariance
  const ok1: [number, string] & Readonly<Array<number | string>> = [0, '']; // ok
  const ok4: [Array<number>] & Iterable<Array<number>> = [[1]]; // ok
  const i3: ([number, string] | Array<number>) & [number, string] = [1, 'a']; // ok
  const ok6: [number, string] & (Array<boolean> | ReadonlyArray<number | string>) = [0, '']; // ok

  // RestArguments under mutable Array targets
  declare function idRest<T extends ReadonlyArray<unknown>>(...args: T): T;
  const arrRest: Array<number> = idRest(1, 2, 3); // ok
}
