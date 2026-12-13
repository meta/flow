/**
 * @format
 * @flow
 */

class X {
  p: number;
}
class Y {
  p: number;
}
class Z {}
class W<T> {
  p: T;
}

type A = number | string;
true as A;

type B = string | {p: string};
42 as B;
({p: 42}) as B;

type C = string | {a: {b: string}} | boolean | {a: {b: boolean}};
42 as C;
({a: {b: 42}}) as C;

type D = string | {a: string} | {a: {b: string}};
42 as D;
({a: 42}) as D;
({a: {b: 42}}) as D;

type E = X | interface {p: string};
42 as E;
new X() as E;
new Y() as E;
new Z() as E;
({p: true}) as E;

type F = interface {p: string} | ReadonlyArray<string> | [string, string];
42 as F;
({p: 42}) as F;
({}) as F;
new Y() as F;
new Z() as F;
[1] as [number] as F;
[1, 2] as [number, number] as F;
[1, 2, 3] as [number, number, number] as F;
null as any as Array<number> & {p: number} as F;

type G = string | Z;
42 as G;
({}) as G;

type M = W<string> | interface {p: string};
new W() as W<number> as M;

// Non-speculative failing flow must not poison a subsequent union speculation.
type SBox<T> = {readonly p: T};
type SA = {readonly a_rec: SBox<SA>, readonly z_bad: number};
type SB = {readonly a_rec: SBox<SB> | boolean, readonly z_bad: string};
declare const sa: SA;
declare const sboxA: SBox<SA>;
[sa, sboxA] as [SB, SBox<SB> | boolean];

// Recursive cycle with nested union speculation while outer failing flow is active.
type CA = {readonly x: CB, readonly y: CC};
type CB = {readonly c: CC, readonly bad: number};
type CC = {readonly a: CA, readonly b: CB};
type CA2 = {readonly x: CB2, readonly y: CC2 | boolean};
type CB2 = {readonly c: CC2, readonly bad: string};
type CC2 = {readonly a: CA2, readonly b: CB2};
declare const ca: CA;
ca as CA2;

// Separate failing statement followed by union speculation on the same types.
sa as SB;
sboxA as SBox<SB> | boolean;

// Transitive failure through a cached Failed non-speculative sub-flow.
type TBad = {readonly v: number};
type TGood = {readonly v: string};
type TWrapA = {readonly x: TGood};
type TWrapB = {readonly y: TGood};
declare const twrapA: {readonly x: TBad};
declare const twrapB: {readonly y: TBad};
[twrapA, twrapB, twrapB] as [TWrapA, TWrapB, TWrapB | boolean];

// Sibling-frame re-entry on a mutually recursive failing diamond stays linear
// and never leaves Failed entries Clean for subsequent union speculation.
type ML0 = {readonly aa_up: ML1};
type ML1 = {readonly aa_up: ML2, readonly b1: ML0, readonly b2: ML0};
type ML2 = {readonly aa_up: ML3, readonly b1: ML1, readonly b2: ML1};
type ML3 = {readonly aa_up: MRoot, readonly b1: ML2, readonly b2: ML2};
type MRoot = {readonly a_top: ML3, readonly z: number};
type MU0 = {readonly aa_up: MU1};
type MU1 = {readonly aa_up: MU2, readonly b1: MU0, readonly b2: MU0};
type MU2 = {readonly aa_up: MU3, readonly b1: MU1, readonly b2: MU1};
type MU3 = {readonly aa_up: MURoot, readonly b1: MU2, readonly b2: MU2};
type MURoot = {readonly a_top: MU3, readonly z: string};
declare const mDiamond: {
  readonly first: ML0,
  readonly second: MRoot,
  readonly third: ML0,
};
mDiamond as {
  readonly first: MU0,
  readonly second: MURoot,
  readonly third: MU0 | boolean,
};
