import type {
  AnyNum,
  BoolStr,
  IncompABBC,
  NumStr,
  NumStrWithBadNamed,
  NumStrWithNamed,
  StrNum,
  StrUnknownNum,
} from './unification_defs';

// Direct UnifyT via invariant Array<T> (exercises unification_helpers.rs directly)
{
  // Pass 1: exact resolved keys unify regardless of declaration order
  declare const arr: Array<NumStr>;
  arr as Array<StrNum>; // OK
  arr as Array<BoolStr>; // ERROR: number vs boolean on [number] indexer
  arr as Array<{[index: number]: number}>; // ERROR: unmatched [string] indexer
  arr as Array<{[key: string]: string}>; // ERROR: unmatched [number] indexer

  // Pass 2: `any` key matches remaining concrete key after exact keys pair up
  declare const anyArr: Array<AnyNum>;
  anyArr as Array<AnyNum>; // OK (reflexivity)
  anyArr as Array<StrUnknownNum>; // OK ([number] pairs first, then [any] pairs with [string])

  // unify_prop_with_dicts: named prop on one side unifies with most-specific matching indexer
  declare const withNamed: Array<NumStrWithNamed>;
  withNamed as Array<NumStr>; // OK: '0' -> [number]: number, 'foo' -> [string]: string
  arr as Array<NumStrWithNamed>; // OK (symmetric)

  declare const withBadNamed: Array<NumStrWithBadNamed>;
  withBadNamed as Array<NumStr>; // ERROR: '0': string vs [number]: number

  // Unifying object with no indexer against multi-indexer object fails on missing indexer
  declare const plainArr: Array<{a: number}>;
  plainArr as Array<NumStr>; // ERROR: missing indexers
  arr as Array<{a: number}>; // ERROR: missing indexers

  // Single-indexer unification unchanged (and numeric prop matches single [number] indexer)
  declare const singleArr: Array<{[key: string]: number}>;
  singleArr as Array<{[key: string]: number}>; // OK
  singleArr as Array<{[key: string]: string}>; // ERROR: number vs string
  declare const singleNumArr: Array<{0: number, [index: number]: number}>;
  singleNumArr as Array<{[index: number]: number}>; // OK
  declare const singleNumBadArr: Array<{0: string, [index: number]: number}>;
  singleNumBadArr as Array<{[index: number]: number}>; // ERROR: string vs number

  // Numeric prop keys also unify against template-literal and string-mapping indexers
  declare const singleTplArr: Array<{0: number, [k: `0${string}`]: number}>;
  singleTplArr as Array<{[k: `0${string}`]: number}>; // OK
  declare const singleNumTplArr: Array<{0: number, [k: `${number}`]: number}>;
  singleNumTplArr as Array<{[k: `${number}`]: number}>; // OK
  type UpperStr = Uppercase<string>;
  declare const singleUpperArr: Array<{readonly 0: number, readonly [k: UpperStr]: number}>;
  singleUpperArr as Array<{readonly [k: UpperStr]: number}>; // OK
}

// Direct UnifyT with an unresolved tvar (triggers __unify_inner in unification_helpers.rs)
{
  declare function unifyTwo<T>(a: {v: T}, b: {v: T}): T;
  declare const numStrBox: {v: NumStr};
  declare const strNumBox: {v: StrNum};
  declare const boolStrBox: {v: BoolStr};
  declare const anyNumBox: {v: AnyNum};
  declare const strUnknownNumBox: {v: StrUnknownNum};
  declare const withNamedBox: {v: NumStrWithNamed};
  declare const withBadNamedBox: {v: NumStrWithBadNamed};

  unifyTwo(numStrBox, strNumBox); // OK
  unifyTwo(numStrBox, boolStrBox); // ERROR: number vs boolean on [number] indexer
  unifyTwo(anyNumBox, strUnknownNumBox); // OK: Pass 1 pairs [number], Pass 2 pairs [any] with [string]
  unifyTwo(withNamedBox, numStrBox); // OK: unify_prop_with_dicts routes '0' -> [number], 'foo' -> [string]
  unifyTwo(withBadNamedBox, numStrBox); // ERROR: '0': string vs [number]: number
}

// Invariant object property check (exercises DictsSubtypingContext + UnifyT)
{
  declare const box: {v: NumStr};
  box as {v: StrNum}; // OK
  box as {v: BoolStr}; // ERROR

  declare const anyBox: {v: AnyNum};
  anyBox as {v: AnyNum}; // OK (reflexivity with shadowed [number] under [any])
  anyBox as {v: StrUnknownNum}; // OK

  declare const incompArr: Array<IncompABBC>;
  incompArr as Array<IncompABBC>; // OK
}
