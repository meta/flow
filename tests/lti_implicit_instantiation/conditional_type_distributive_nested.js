// The nested conditional type sees `T` in the member of the distributive conditional type and is
// decided, as in TypeScript.
type Nested<P> = P extends unknown ? (string extends keyof P ? empty : P) : empty;
declare function f<T>(x: Nested<{v: T}>): T;
const r = f({v: 1});
r as number; // ok
r as empty; // error: number ~> empty

// `T` in the extends type of the nested conditional type is undecided, so it takes its default, as
// it does without the distributive conditional type.
type InExtends<P> = P extends unknown ? ({readonly v: string} extends P ? P : number) : empty;
declare function g<T = unknown>(x: InExtends<{readonly v: T}>): T;
const s = g({v: 'a'});
s as empty; // error: unknown ~> empty

// The same when the nested conditional type is a member of a union in the branch.
type NestedUnion<P> = P extends unknown
  ? ((string extends keyof P ? empty : {tag: 'a', v: P}) | {tag: 'b', v: number})
  : empty;
declare function fUnion<T>(x: NestedUnion<{v: T}>): T;
const ru = fUnion({tag: 'a', v: {v: 1}});
ru as number; // ok
ru as empty; // error: number ~> empty

type InExtendsUnion<P> = P extends unknown
  ? (({readonly v: string} extends P ? P : number) | boolean)
  : empty;
declare function gUnion<T = unknown>(x: InExtendsUnion<{readonly v: T}>): T;
const su = gUnion({v: 'a'});
su as empty; // error: unknown ~> empty

// Deeper chain landing on a union containing another conditional type.
type Chain3Union<P> = P extends unknown
  ? P extends unknown
    ? P extends unknown
      ? (string extends keyof P ? empty : P) | boolean
      : empty
    : empty
  : empty;
declare function fChain3<T>(x: Chain3Union<{v: T}>): T;
const rc = fChain3({v: 1});
rc as number; // ok
rc as empty; // error: number ~> empty
