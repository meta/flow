// Property lookup and specificity (order-independent)
{
  type NumThenStr = {[index: number]: Elem, [name: string]: string};
  type StrThenNum = {[name: string]: string, [index: number]: Elem};

  declare const a: NumThenStr;
  declare const b: StrThenNum;
  declare const n: number;
  declare const s: string;

  a[0] as Elem; // OK
  a['0'] as Elem; // OK (numeric string key prefers number indexer)
  a[n] as Elem; // OK
  a.foo as string; // OK
  a['foo'] as string; // OK
  a[s] as string; // OK
  a[0] as string; // ERROR: Elem ~> string
  a['foo'] as Elem; // ERROR: string ~> Elem
  a[true]; // ERROR: boolean ~> number | string

  // Identical regardless of declaration order
  b[0] as Elem; // OK
  b['0'] as Elem; // OK
  b[n] as Elem; // OK
  b.foo as string; // OK
  b['foo'] as string; // OK
  b[s] as string; // OK
  b[0] as string; // ERROR: Elem ~> string
  b['foo'] as Elem; // ERROR: string ~> Elem
}

// Template literal and symbol indexers
{
  type MultiKey = {
    [k: `data-${string}`]: number,
    [k: string]: string,
    [k: symbol]: boolean,
  };
  declare const m: MultiKey;
  declare const sym: symbol;
  declare const dataKey: `data-${string}`;

  m['data-id'] as number; // OK
  m[dataKey] as number; // OK
  m['other'] as string; // OK
  m[sym] as boolean; // OK
  m['data-id'] as string; // ERROR: number ~> string
  m[sym] as string; // ERROR: boolean ~> string
}

// Incomparable overlapping indexers intersect values and combine variance
{
  type Overlap = {
    [k: `a${string}` | `b${string}`]: {x: number, ...},
    [k: `b${string}` | `c${string}`]: {y: string, ...},
  };
  declare const o: Overlap;
  o['a'] as {x: number, ...}; // OK
  o['c'] as {y: string, ...}; // OK
  o['b'] as {x: number, y: string, ...}; // OK (intersection of both)
  o['b'] = {x: 1, y: 'ok'}; // OK
  o['b'] = {x: 1}; // ERROR: missing y

  type OverlapRO = {
    readonly [k: `a${string}` | `b${string}`]: {x: number, ...},
    [k: `b${string}` | `c${string}`]: {y: string, ...},
  };
  declare const ro: OverlapRO;
  ro['b'] as {x: number, y: string, ...}; // OK
  ro['b'] = {x: 1, y: 'no'}; // ERROR: readonly on first indexer forbids write
}

// Subtyping: reflexivity, order independence, narrowing, variance
{
  type Both = {[index: number]: SubElem, [name: string]: Elem};
  type BothRev = {[name: string]: Elem, [index: number]: SubElem};
  type BothRO = {readonly [index: number]: SubElem, readonly [name: string]: Elem};
  type StrOnly = {[name: string]: Elem};
  type StrOnlyRO = {readonly [name: string]: Elem};
  type NumOnlyRO = {readonly [index: number]: SubElem};

  declare const both: Both;
  declare const bothRev: BothRev;
  declare const strOnly: StrOnly;
  declare const numOnlyRO: NumOnlyRO;

  // Reflexive and order-independent
  both as Both; // OK
  both as BothRev; // OK
  bothRev as Both; // OK
  both as BothRO; // OK

  // Dropping the numeric indexer is sound only when the supertype is readonly
  both as StrOnlyRO; // OK (SubElem <: Elem covariantly)
  both as StrOnly; // ERROR: mutable [string]: Elem would allow writing Elem into [number]: SubElem

  // Wider single indexer covers both when values match
  strOnly as {[index: number]: Elem, [name: string]: Elem}; // OK

  // Missing string indexer fails
  numOnlyRO as {readonly [index: number]: SubElem, readonly [name: string]: Elem}; // ERROR

  // Incompatible sub-indexer value fails
  declare const bad: {[index: number]: boolean, [name: string]: string};
  bad as {readonly [name: string]: string}; // ERROR: boolean ~> string

  // Flow-strict rejects extra lower indexer not covered by upper
  both as NumOnlyRO; // ERROR: string ~> number
}

// Lower object properties against multiple upper indexers
{
  type Target = {[index: number]: Elem, [name: string]: string};
  declare const elem: Elem;
  ({0: elem, foo: 'hi'}) as Target; // OK
  ({0: 'bad', foo: 'hi'}) as Target; // ERROR: 'bad' ~> Elem
  ({0: elem, foo: 123}) as Target; // ERROR: 123 ~> string
}

// Unification is order-independent
{
  declare const boxA: {v: {[index: number]: number, [name: string]: string}};
  declare const boxB: {v: {[name: string]: string, [index: number]: number}};
  declare const boxC: {v: {[index: number]: number}};
  boxA as typeof boxB; // OK
  boxA as typeof boxC; // ERROR: missing string indexer
}

// HTMLFormElement-like interface, merged libdef interfaces, declare class, and ArrayLike
{
  declare const form: FormLike;
  form[0] as Elem; // OK
  form[0] as number; // ERROR: Elem ~> number
  form['foo'] as any; // OK
  form.action as string; // OK
  form.length as number; // OK

  // Structural interface subtyping & implicit instantiation (Array.from-style)
  interface MyArrayLike<T> {
    readonly length: number;
    readonly [n: number]: T;
  }
  declare function fromArrayLike<T>(items: MyArrayLike<T>): Array<T>;
  form as MyArrayLike<Elem>; // OK
  form as MyArrayLike<string>; // ERROR: Elem ~> string
  const elems = fromArrayLike(form);
  elems as Array<Elem>; // OK
  elems as Array<string>; // ERROR: Elem ~> string

  // Merged libdef interface has both indexers
  declare const merged: MergedLib;
  merged[0] as number; // OK
  merged['a'] as string; // OK
  merged[0] as string; // ERROR: number ~> string

  // declare class with multiple indexers
  const mc = new MultiClass();
  mc[0] as Elem; // OK
  mc['foo'] as any; // OK
  mc[0] as number; // ERROR: Elem ~> number
}

// ObjectKit: Partial, Readonly, Omit, spread, interface extends
{
  type Multi = {a: boolean, [index: number]: Elem, [name: string]: string};
  declare const partial: Partial<Multi>;
  partial.a as boolean | void; // OK
  partial[0] as Elem | void; // OK
  partial['foo'] as string | void; // OK
  partial[0] as string | void; // ERROR: Elem ~> string

  declare const ro: Readonly<Multi>;
  ro[0] as Elem; // OK
  ro['foo'] as string; // OK
  ro[0] = new Elem(); // ERROR: cannot write readonly

  declare const multiVal: Multi;
  const {a: _a, ...rest} = multiVal;
  rest[0] as Elem; // OK
  rest['foo'] as string; // OK
  rest[0] as string; // ERROR: Elem ~> string

  declare const picked: Pick<Multi, number | string>;
  picked[0] as Elem; // OK
  picked['foo'] as string; // OK
  picked[0] as string; // ERROR: Elem ~> string

  type SymStr = {a: boolean, [k: symbol]: Elem, [name: string]: string};
  declare const sym: symbol;
  declare const omitted: Omit<SymStr, 'a'>;
  omitted[sym] as Elem; // OK
  omitted['foo'] as string; // OK
  omitted.a as string; // OK (falls back to string indexer after omitting 'a')
  omitted[sym] as string; // ERROR: Elem ~> string

  declare const spread: {...Multi, b: number};
  spread.b as number; // OK
  spread[0] as Elem; // OK
  spread['foo'] as string; // OK

  // Interface inheritance preserves indexers from both child and parent
  interface BaseStr {
    [name: string]: string;
  }
  interface DerivedNum extends BaseStr {
    [index: number]: Elem;
  }
  declare const derived: DerivedNum;
  derived[0] as Elem; // OK
  derived['foo'] as string; // OK
  declare const partialDerived: Partial<DerivedNum>;
  partialDerived[0] as Elem | void; // OK
  partialDerived['foo'] as string | void; // OK
}

// keyof and $Values
{
  type Multi2 = {a: boolean, [k: symbol]: Elem, [name: string]: string};
  declare const k: keyof Multi2;
  k as string | symbol; // OK
  k as string; // ERROR: symbol ~> string

  declare const v: Values<Multi2>;
  v as boolean | Elem | string; // OK
  v as boolean | string; // ERROR: Elem ~> boolean | string
}

// Regression tests for soundness & edge cases
import type {V1, V2} from './exports_test';
{
  // Annotation inference over union-keyed multiple indexers
  declare const v1: V1;
  declare const v2: V2;
  v1 as number; // OK
  v1 as string; // ERROR: number ~> string
  v2 as Elem; // OK
  v2 as string; // ERROR: Elem ~> string (not silently any!)

  // Polarity errors when lower and upper have opposite polarities
  declare const ro: {readonly [k: number]: number, readonly [k: `b${string}`]: boolean};
  const wo: {writeonly [k: string]: string} = ro; // ERROR: polarity mismatch
  declare const w: {writeonly [k: number]: number, writeonly [k: symbol]: boolean};
  const r: {readonly [k: string]: string} = w; // ERROR: polarity mismatch

  // Covariant sub-dicts must still check numeric sub-indexers
  declare const numStrRO: {readonly [k: `a${string}`]: number, readonly [k: number]: string};
  numStrRO as {readonly [k: string]: number}; // ERROR: string ~> number

  // Partially overlapping lower indexers
  type PartialL = {[k: boolean | symbol]: boolean, [k: symbol | bigint]: string | boolean};
  type PartialU = {[k: boolean]: boolean, [k: symbol | bigint]: string | boolean};
  declare const pl: PartialL;
  pl as PartialL; // OK (reflexive)
  pl as PartialU; // ERROR: writing string into symbol would violate boolean

  // Upper indexer keyed by `any` checks all lower indexers
  declare const ns: {[index: number]: number, [name: string]: string};
  ns as {[k: any]: number}; // ERROR: string ~> number

  // `any` key lookup unions values instead of dropping wider indexers
  declare const anyKey: any;
  declare const formAny: FormLike;
  formAny[anyKey] as number; // OK (Element | any = any)
  ns[anyKey] as number; // ERROR: string ~> number
  ns[anyKey] = 'hi'; // OK
  ns[anyKey] = 42; // OK
  ns[anyKey] = true; // ERROR: boolean ~> number | string

  // Incomparable overlapping lower indexers subtype intersected upper props/indexers
  type Overlap2 = {[k: number | `b${string}`]: {x: number, ...}, [k: `b${string}` | symbol]: {y: string, ...}};
  declare const ov: Overlap2;
  ov as {readonly b: {x: number, y: string, ...}, ...}; // OK
  ov as interface {readonly [k: `b${string}`]: {x: number, y: string, ...}}; // OK

  // Mixed union key `number | \`a${string}\`` is a sub-domain of `string`
  declare const mixedKey: {[k: number | `a${string}`]: string, [k: string]: string};
  mixedKey as {readonly [k: string]: string}; // OK

  // Implicit instantiation routes numeric property names to `[index: number]`
  declare function inferPair<T, U>(x: {[index: number]: T, [name: string]: U}): [T, U];
  const pair = inferPair({0: 123, foo: 'hi'});
  pair[0] as number; // OK
  pair[1] as string; // OK
  pair[0] as string; // ERROR: number ~> string

  declare function inferZero<T>(x: {0: T, ...}): T;
  declare const multiForInfer: {[index: number]: Elem, [name: string]: string};
  const zeroElem = inferZero(multiForInfer);
  zeroElem as Elem; // OK
  zeroElem as string; // ERROR: Elem ~> string

  // Unification: `any` key reflexivity and numeric prop routing
  declare const anyBox: {v: {[k: any]: number, [k: string]: string}};
  anyBox as typeof anyBox; // OK

  declare const numStrBox: {v: {[index: number]: number, [name: string]: string}};
  declare const okZeroBox: {v: {0: number, [index: number]: number, [name: string]: string}};
  declare const badZeroBox: {v: {0: string, [index: number]: number, [name: string]: string}};
  okZeroBox as typeof numStrBox; // OK
  badZeroBox as typeof numStrBox; // ERROR: string ~> number

  // Interface inheritance & multiple inheritance pick most specific indexer order-independently
  interface BaseNum {
    [index: number]: number;
  }
  interface DerivedStr extends BaseNum {
    [name: string]: string;
  }
  declare const derivedStr: DerivedStr;
  derivedStr[0] as number; // OK
  derivedStr['foo'] as string; // OK
  derivedStr[0] as string; // ERROR: number ~> string

  interface IfaceA {
    [index: number]: number;
  }
  interface IfaceB {
    [name: string]: string;
  }
  interface MultiExt1 extends IfaceA, IfaceB {}
  interface MultiExt2 extends IfaceB, IfaceA {}
  declare const me1: MultiExt1;
  declare const me2: MultiExt2;
  me1[0] as number; // OK
  me2[0] as number; // OK
  me1 as interface {readonly [index: number]: number}; // OK
  me2 as interface {readonly [index: number]: number}; // OK

  // ObjectKit: spread overwrite soundness, intersection across sub-domains, semi-homomorphic remap
  type SpreadL = {[index: number]: Elem, [name: string]: Elem | string};
  type SpreadR = {[name: string]: string};
  type BadSpread = {...SpreadL, ...SpreadR}; // ERROR: string ~> Elem

  type InterA = {[index: number]: {a: number, ...}, [name: string]: {s: string, ...}};
  type InterB = {[name: string]: {b: boolean, ...}};
  type InterC = {...(InterA & InterB)};
  declare const ic: InterC;
  ic[0].a as number; // OK
  ic[0].b as boolean; // OK
  ic['foo'].b as boolean; // OK

  type RemapM1 = {[index: number]: Elem, [name: string]: string};
  type RemapM2 = {[name: string]: string, [index: number]: Elem};
  type RemapR1 = {[K in number | string as K]: RemapM1[K]};
  type RemapR2 = {[K in number | string as K]: RemapM2[K]};
  declare const rr1: RemapR1;
  declare const rr2: RemapR2;
  rr1[0] as Elem; // OK
  rr1['foo'] as string; // OK
  rr2[0] as Elem; // OK
  rr2['foo'] as string; // OK
  rr1[0] as string; // ERROR: Elem ~> string
  rr2[0] as string; // ERROR: Elem ~> string

  // `slice_of_keys` preserves `any` alongside `string` (does not drop `any`)
  type AnyOrStrMapped = {[K in any | string]: number};
  declare const aos: AnyOrStrMapped;
  declare const symKey: symbol;
  aos[symKey] as number; // OK
  aos['foo'] as number; // OK
  aos[symKey] as string; // ERROR: number ~> string

  // Multi-dict `as` remap collapsing to the same key unions values (not intersects)
  type CollapseSrc = {[index: number]: number, [name: string]: string};
  type Collapsed = {[K in keyof CollapseSrc as string]: CollapseSrc[K]};
  declare const collapsed: Collapsed;
  collapsed['foo'] as number | string; // OK
  collapsed['foo'] as number; // ERROR: string ~> number

  // Unresolved indexer key records key constraint on computed read
  function readUnresolved<K>(o: {[index: number]: number, [k: K]: string}) {
    o[true]; // ERROR when called with K = string
  }
  declare const numStrObj: {[index: number]: number, [k: string]: string};
  readUnresolved(numStrObj);

  // Partially overlapping lower indexers are value-checked even when no single dict covers upper
  declare const partialCov: {[k: boolean]: string, [k: symbol | bigint]: number};
  partialCov as {readonly [k: boolean | symbol]: string}; // ERROR: number ~> string

  // Sibling intersection members with same-key indexers are preserved regardless of order
  interface SibA {
    [k: string]: {a: number, ...};
  }
  interface SibB {
    [k: string]: {b: string, ...};
  }
  interface SibAB extends SibA, SibB {}
  interface SibBA extends SibB, SibA {}
  declare const sibAB: SibAB;
  declare const sibBA: SibBA;
  sibAB as interface {readonly [k: string]: {a: number, b: string, ...}}; // OK
  sibBA as interface {readonly [k: string]: {a: number, b: string, ...}}; // OK

  // Opaque/generic keys conservatively overlap in spread (string-bounded generic is disjoint from symbol)
  opaque type StrKey: string = string;
  type BadOpaqueSpread = {...SpreadL, ...{[k: StrKey]: string}}; // ERROR: string ~> Elem
  function goodGenericSpread<K extends string>(
    a: {[k: string]: string, [k: symbol]: number},
    b: {[k: K]: string},
  ) {
    const c = {...a, ...b}; // OK: K <: string is disjoint from symbol
    c['foo'] as string; // OK
    c[symKey] as number; // OK
  }
  function badGenericSpread<K extends string>(
    a: {[index: number]: Elem, [name: string]: Elem | string},
    b: {[k: K]: string},
  ) {
    const c = {...a, ...b}; // ERROR: K <: string overlaps number, string ~> Elem
    void c;
  }
  void goodGenericSpread;
  void badGenericSpread;

  // Computed union keys: partially-matching union errors, fully-matching union yields union value
  declare const strOrBool: string | boolean;
  ns[strOrBool]; // ERROR: boolean is incompatible with number | string
  declare const numOrFoo: 0 | 'foo';
  declare const numFooObj: {[index: number]: number, [k: `foo${string}`]: string};
  numFooObj[numOrFoo] as number | string; // OK
  numFooObj[numOrFoo] as number; // ERROR: string ~> number

  // Legacy $call check only targets upper indexers whose key accepts "$call"
  declare const callable: {(): void};
  callable as {[index: number]: Elem, readonly [name: string]: any}; // OK

  // Implicit instantiation with numeric + template indexers routes props to their matching indexer
  function pickByKey<N, S>(o: {[index: number]: N, [k: `a${string}`]: S}): [N, S] {
    throw 0;
  }
  const [pickedN, pickedS] = pickByKey({0: 42, a: 'hi'});
  pickedN as number; // OK
  pickedS as string; // OK
  pickedN as string; // ERROR: number ~> string

  // Diamond / shared ancestor order independence in instance structural subtyping
  interface DiamondBase {
    readonly [k: string]: number | string;
  }
  interface DiamondDerived extends DiamondBase {
    readonly [k: string]: string;
  }
  interface DiamondDB extends DiamondDerived, DiamondBase {}
  interface DiamondBD extends DiamondBase, DiamondDerived {}
  declare const ddb: DiamondDB;
  declare const dbd: DiamondBD;
  ddb as interface {readonly [k: string]: number | string}; // OK
  dbd as interface {readonly [k: string]: number | string}; // OK

  // Reflexive unification of duplicate equivalent keys does not cross-unify values
  type DupAny = {[k: any]: number, [k: any]: string};
  declare const dupBox: {v: DupAny};
  dupBox as {v: DupAny}; // OK

  // Union-bounded opaque key covered by union of dict keys yields union (not error-any)
  opaque type NumOrStr: number | string = number | string;
  declare const numOrStrKey: NumOrStr;
  ns[numOrStrKey] as number | string; // OK
  ns[numOrStrKey] as boolean; // ERROR: number | string ~> boolean

  // Upper-indexer shadowing applies even without a covering lower dict
  declare const subNoCover: {readonly [k: number]: number, readonly [k: symbol]: string};
  subNoCover as {readonly [k: number]: number, readonly [k: string | symbol]: string}; // OK

  // Distinct generic instantiations sharing a class_id are both collected regardless of order
  interface GenMixin<T> {
    readonly [k: string]: T;
  }
  interface TwoMixinsAB extends GenMixin<{a: number, ...}>, GenMixin<{b: string, ...}> {}
  interface TwoMixinsBA extends GenMixin<{b: string, ...}>, GenMixin<{a: number, ...}> {}
  declare const tmAB: TwoMixinsAB;
  declare const tmBA: TwoMixinsBA;
  tmAB as interface {readonly [k: string]: {a: number, b: string, ...}}; // OK
  tmBA as interface {readonly [k: string]: {a: number, b: string, ...}}; // OK
  tmAB as interface {readonly [k: string]: {a: number, b: number, ...}}; // ERROR: string ~> number
  tmBA as interface {readonly [k: string]: {a: number, b: number, ...}}; // ERROR: string ~> number

  // Implicit instantiation skips shadowed lower sub-dicts even without a covering lower dict
  function pickShadow<T, U>(o: {
    readonly [k: string | symbol]: T,
    readonly [k: number | `foo${string}`]: U,
  }): [T, U] {
    throw 0;
  }
  declare const shadowArg: {readonly [k: number]: number, readonly [k: symbol]: string};
  const [shadowT, shadowU] = pickShadow(shadowArg);
  shadowT as string; // OK (not polluted by number from shadowed [number])
  shadowU as number; // OK

  // Self-spread of TS-shaped {[number]: 'a', [string]: string} skips shadowed (string, number) pair
  type NarrowNumObj = {[index: number]: 'a', [name: string]: string};
  declare const narrowNum: NarrowNumObj;
  const selfSpread = {...narrowNum, ...narrowNum}; // OK
  selfSpread[0] as 'a'; // OK
  selfSpread['foo'] as string; // OK

  // Unifying {[k: any]: unknown, [i: number]: Elem} with {[k: string]: unknown, [i: number]: Elem}
  declare const anyNumBox: {v: {[k: any]: unknown, [index: number]: Elem}};
  anyNumBox as {v: {[k: string]: unknown, [index: number]: Elem}}; // OK

  // ObjectKitIntersection restricts key domains to what both sides allow:
  // `{[?string]: A} & {[string]: B}` narrows keys to `string`.
  declare const baseDict: {[key: string]: unknown};
  declare const maybeInter: {[key: ?string]: number} & {[key: string]: number};
  const spreadMaybeInter: {[key: string]: unknown} = {...baseDict, ...maybeInter}; // OK

  // `{readonly [string]: any} & Readonly<{[TKey]: TValue, ...}>` narrows keys to `TKey`.
  function spreadGenericInter<
    TKey extends string,
    TValue extends unknown,
    TVars extends {readonly [key: string]: any} & Readonly<{[key: TKey]: TValue, ...}>,
  >(vars: TVars, key: TKey, val: TValue): Readonly<{[key: TKey]: TValue, ...}> {
    const copy = {...vars};
    copy[key] = val;
    return copy; // OK
  }

  // Object intersection `{[number]: A} & {[string]: B}` restricts keys to `number`.
  type InterOneEach = {...({[index: number]: {a: number, ...}} & {[name: string]: {b: string, ...}})};
  declare const interOneEach: InterOneEach;
  interOneEach[0].a as number; // OK
  interOneEach[0].b as string; // OK
  interOneEach['foo']; // ERROR: `'foo'` is incompatible with `number`

  // Object intersection `{[number]: A, [string]: B} & {[string]: C}` preserves both domains.
  type InterMultiSingle = {
    ...({[index: number]: {a: number, ...}, [name: string]: {b: string, ...}} & {
      [name: string]: {c: boolean, ...},
    }),
  };
  declare const interMultiSingle: InterMultiSingle;
  interMultiSingle[0].a as number; // OK
  interMultiSingle[0].c as boolean; // OK
  interMultiSingle['foo'].b as string; // OK
  interMultiSingle['foo'].c as boolean; // OK
  interMultiSingle['foo'].a; // ERROR: property `a` missing on `{b: string, ...} & {c: boolean, ...}`

  // Interface inheritance (ObjectKitInheritance) preserves indexers additively across supers.
  interface InterNum {
    [index: number]: {a: number, ...};
  }
  interface InterStr {
    [name: string]: {b: string, ...};
  }
  interface InterBoth extends InterNum, InterStr {}
  declare const spreadInterBoth: {...InterBoth};
  spreadInterBoth[0].a as number; // OK
  spreadInterBoth[0].b as string; // OK
  spreadInterBoth['foo'].b as string; // OK
  spreadInterBoth['foo'].a; // ERROR: property `a` missing on `{b: string, ...}`

  // Partial overlap between a covered indexer and a more-specific indexer on the other side:
  // `{[string|symbol|boolean]: A, [boolean|symbol]: X} & {[symbol|`c${string}`]: B}` resolves `symbol` to `X & B` and `'c'` to `A & B`.
  type InterPartialOverlap = {
    ...({[key: string | symbol | boolean]: {a: number, ...}, [key: boolean | symbol]: {x: boolean, ...}} & {
      [key: symbol | `c${string}`]: {b: string, ...},
    }),
  };
  declare const interPartial: InterPartialOverlap;
  declare const interPartialSym: symbol;
  interPartial[interPartialSym].x as boolean; // OK
  interPartial[interPartialSym].b as string; // OK
  interPartial[interPartialSym].a; // ERROR: property `a` missing on `{x: boolean, ...} & {b: string, ...}`
  interPartial['c'].a as number; // OK
  interPartial['c'].b as string; // OK
  interPartial['c'].x; // ERROR: property `x` missing on `{a: number, ...} & {b: string, ...}`
  interPartial['a']; // ERROR: property `a` missing

  // Matched equivalence on one side plus an incomparable overlapping indexer on the other:
  // `{[number|symbol]: X} & {[number|symbol]: Y, [symbol|`c${string}`]: B}` resolves `0` to `X & Y` and `sym` to `X & Y & B`.
  type InterMatchedOverlap = {
    ...({[key: number | symbol]: {x: number, ...}} & {
      [key: number | symbol]: {y: string, ...},
      [key: symbol | `c${string}`]: {b: boolean, ...},
    }),
  };
  declare const interMatchedOverlap: InterMatchedOverlap;
  declare const interSymKey: symbol;
  interMatchedOverlap[0].x as number; // OK
  interMatchedOverlap[0].y as string; // OK
  interMatchedOverlap[0].b; // ERROR: property `b` missing on `{x: number, ...} & {y: string, ...}`
  interMatchedOverlap[interSymKey].x as number; // OK
  interMatchedOverlap[interSymKey].y as string; // OK
  interMatchedOverlap[interSymKey].b as boolean; // OK
  interMatchedOverlap['c']; // ERROR: property `c` missing

  // Mapped type over numeric literal union groups into one union-keyed indexer (preserving
  // contextual typing and avoiding per-literal indexer blowup).
  type NumIds = 0 | 1 | 2;
  type NumIdMap = {[K in NumIds]: Array<string>};
  declare const numIdMap: NumIdMap;
  declare const numId: NumIds;
  numIdMap[numId] = [1, 2].map(x => x); // ERROR on callback return `x`, not `numIdMap[numId]`

  // Spread overlap checks catch branded intersections, template literals, and 'NaN' against `number`.
  declare const numStrSpread: {[index: number]: number, [name: string]: number | boolean};
  declare const brandedStrObj: {[k: string & {...}]: boolean};
  declare const tmplStrObj: {[k: `1${string}`]: boolean};
  const badBrandSpread = {...numStrSpread, ...brandedStrObj}; // ERROR: boolean ~> number
  const badTmplSpread = {...numStrSpread, ...tmplStrObj}; // ERROR: boolean ~> number
  function checkBadNanSpread<K extends 'NaN'>(
    a: {[index: number]: number, [name: string]: number | boolean},
    b: {[k: K]: boolean},
  ) {
    const badNanSpread = {...a, ...b}; // ERROR: boolean ~> number
    void badNanSpread;
  }
  void badBrandSpread;
  void badTmplSpread;
  void checkBadNanSpread;

  // Intersection of an overlapping multi-indexer type with itself stays idempotent.
  type OverlapSelf = {[k: number | symbol]: number, [k: symbol | `c${string}`]: string};
  declare const selfArr: Array<{...(OverlapSelf & OverlapSelf)}>;
  selfArr as Array<OverlapSelf>; // OK

  // NameRemap merges named-prop extra indexers per-key and propagates broader remapped dicts.
  type RemapExtraSrc = {foo: boolean, bar: null, [k: symbol]: number, [k: string]: string};
  type RemapExtra = {
    [K in keyof RemapExtraSrc as K extends 'foo'
      ? string
      : K extends 'bar'
        ? symbol
        : K]: RemapExtraSrc[K],
  };
  declare const remapExtra: RemapExtra;
  remapExtra['x'] as string | boolean; // OK
  remapExtra['x'] as string; // ERROR: boolean ~> string
  remapExtra[symKey] as number | null; // OK
  remapExtra[symKey] as number; // ERROR: null ~> number

  type RemapNarrowSrc = {[index: number]: number, [name: string]: string};
  type RemapNarrow = {
    [K in keyof RemapNarrowSrc as K extends number ? string : string | symbol]: RemapNarrowSrc[K],
  };
  declare const remapNarrow: RemapNarrow;
  remapNarrow['x'] as number | string; // OK
  remapNarrow['x'] as number; // ERROR: string ~> number

  // Implicit instantiation: concrete indexers absorb matching properties instead of leaking
  // them into a sibling marker-keyed indexer.
  declare function inferUnmatched<K, V>(x: {
    readonly [name: string]: number,
    readonly [k: K]: V,
  }): [K, V];
  const symProp = Symbol('s');
  const [inferredK, inferredV] = inferUnmatched({foo: 1, [symProp]: true});
  inferredK as typeof symProp; // OK
  inferredV as boolean; // OK

  // Semi-homomorphic mapped type over union of disjoint template keys preserves readonly polarity.
  type ReadonlyTmplSrc = {
    readonly [k: `x${string}`]: number,
    readonly [k: `y${string}`]: string,
  };
  type MappedReadonlyTmpl = Pick<ReadonlyTmplSrc, `x${string}` | `y${string}`>;
  declare const mappedRoTmpl: MappedReadonlyTmpl;
  mappedRoTmpl['xa'] as number | string; // OK
  mappedRoTmpl['xa'] = 1; // ERROR: cannot write to read-only indexer

  // Merged interface template-literal indexers: matching patterns conflict, distinct patterns coexist
  interface MergedTplNum {
    [k: `foo_${number}`]: string;
  }
  interface MergedTplNum {
    [k: `foo_${number}`]: number; // ERROR: number ~> string
  }
  interface MergedTplMid {
    [k: `foo_${string}_bar`]: string;
  }
  interface MergedTplMid {
    [k: `foo_${string}_bar`]: number; // ERROR: number ~> string
  }
  interface MergedTplDistinct {
    [k: `foo_${number}`]: string;
  }
  interface MergedTplDistinct {
    [k: `bar_${number}`]: number; // OK: distinct template keys
  }

  // Single non-string indexer does not intersect unrelated named properties in ObjectKit
  type SpreadSingleNumInter = {
    ...({foo: string, 0: {a: number, ...}, ...} & {[index: number]: {b: boolean, ...}, ...}),
  };
  declare const ssni: SpreadSingleNumInter;
  ssni.foo as string; // OK
  ssni.foo as empty; // ERROR: string ~> empty
  ssni[0].a as number; // OK
  ssni[0].b as boolean; // OK

  type SpreadSingleBoolInter = {...({foo: string, ...} & {[k: boolean]: number, ...})};
  declare const ssbi: SpreadSingleBoolInter;
  ssbi.foo as string; // OK (not corrupted to `empty`)
  ssbi.foo as empty; // ERROR: string ~> empty

  type SpreadSingleBigIntInter = {...({foo: string, ...} & {[k: bigint]: number, ...})};
  declare const ssbii: SpreadSingleBigIntInter;
  ssbii.foo as string; // OK (not corrupted to `empty`)
  ssbii.foo as empty; // ERROR: string ~> empty

  // Generic numeric-literal instantiation still dominates matching template indexer
  type WithNumKey<K, V> = {[k: K]: V, [t: `0${string}`]: string};
  declare const wnk: WithNumKey<0, number>;
  wnk[0] as number; // OK
  wnk[0] as empty; // ERROR: number ~> empty

  // Symbol-named prop intersected with `[k: string]` stays unmerged (not bypassing indexer check)
  type SymPropWithStrDict = {[Symbol.iterator]: () => void} & {[k: string]: number};
  const badSymPropWithStrDict: SymPropWithStrDict = {[Symbol.iterator]() {}}; // ERROR: symbol prop fails `[k: string]`
  void badSymPropWithStrDict;

  // Single-dict mapped type remapping keeps distinct destination indexers separate
  type SingleDictRemapSource = {a: string, [k: number]: boolean};
  type SingleDictRemapped = {
    [K in keyof SingleDictRemapSource as K extends 'a' ? `x_${string}` : K]:
      SingleDictRemapSource[K],
  };
  declare const sdr: SingleDictRemapped;
  sdr[0] as boolean; // OK
  sdr[0] as string; // ERROR: boolean ~> string
  sdr['x_foo'] as string; // OK
  sdr['x_foo'] as boolean; // ERROR: string ~> boolean

  // Mapped type remapping propagates narrower->broader and merges overlapping/equivalent keys soundly
  type RemapBroader = {
    [K in keyof SingleDictRemapSource as K extends 'a' ? string : K]: SingleDictRemapSource[K],
  };
  declare const remapBroader: RemapBroader;
  declare const anyStr: string;
  remapBroader[anyStr] as string; // ERROR: boolean ~> string

  type RemapOverlapSrc = {a: string, [k: `foo_${string}`]: number};
  type RemapOverlap = {
    [K in keyof RemapOverlapSrc as K extends 'a' ? `${string}_bar` : K]: RemapOverlapSrc[K],
  };
  declare const remapOverlap: RemapOverlap;
  remapOverlap['foo_bar'] as number; // ERROR: string ~> number
  remapOverlap['foo_bar'] as string; // ERROR: number ~> string

  type RemapCoercedSrc = {a: number, [k: string | number]: boolean};
  type RemapCoerced = {
    [K in keyof RemapCoercedSrc as K extends 'a' ? string : K]: RemapCoercedSrc[K],
  };
  declare const remapCoerced: RemapCoerced;
  remapCoerced['foo'] as boolean; // ERROR: number ~> boolean
  remapCoerced['foo'] as number; // ERROR: boolean ~> number

  type RemapUpperSrc = {a: boolean, [k: string]: number};
  type RemapUpper = {
    [K in keyof RemapUpperSrc as K extends 'a' ? Uppercase<string> : Uppercase<K>]:
      RemapUpperSrc[K],
  };
  declare const remapUpper: RemapUpper;
  remapUpper['ABC'] as number; // ERROR: boolean ~> number
  remapUpper['ABC'] as boolean; // ERROR: number ~> boolean
}
