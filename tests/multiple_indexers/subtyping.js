import type {
  AnyMixedStrMixedRO,
  AnyUnknownNum,
  Base,
  BoolNumStr,
  BothSubBase,
  BothSubBaseRO,
  FlowCovSubBad,
  NumStr,
  NumStrRO,
  OverlapIncompRO,
  OverlapIncompTargetBad,
  OverlapIncompTargetOK,
  PartialCovL,
  PartialL,
  PartialU,
  ReadOnlyAB,
  StrNum,
  StrUnknownNum,
  UnionCovBad,
  UnionCovOK,
  WriteOnlyNumSym,
} from './subtyping_defs';

// 1. `any`-keyed upper indexers (shadowing & reflexivity)
{
  declare const anyNum: AnyUnknownNum;
  declare const strNum: StrUnknownNum;
  declare const numStr: NumStr;
  declare const singleStrRO: {readonly [k: string]: string};

  anyNum as AnyUnknownNum; // OK: reflexivity ([number] shadowed under [any])
  strNum as AnyUnknownNum; // OK: [number] shadowed by upper [number], [string] checked against [any]
  singleStrRO as AnyMixedStrMixedRO; // OK: [string] shadowed by upper [string]
  numStr as {[k: any]: number}; // ERROR: string ~> number on unshadowed [string]
}

// 2. Covering, most-specific selection, and shadowing
{
  declare const numStr: NumStr;
  declare const both: BothSubBase;
  declare const bothRO: BothSubBaseRO;
  declare const boolNumStr: BoolNumStr;

  numStr as StrNum; // OK: declaration order independent
  numStr as NumStrRO; // OK: upper [number] shadows lower [number] from upper [string]
  bothRO as {readonly [name: string]: Base}; // OK: Sub <: Base and Base <: Base
  both as {[name: string]: Base}; // ERROR: mutable [string]: Base vs [number]: Sub
  boolNumStr as {readonly [name: string]: string}; // ERROR: unshadowed [number]: boolean ~> string
}

// 3. Incomparable overlapping lower indexers (property_of_dicts intersection)
{
  declare const ov: OverlapIncompRO;
  ov as OverlapIncompTargetOK; // OK: symbol gets {a: number, ...} & {b: string, ...}
  ov as OverlapIncompTargetBad; // ERROR: string ~> number on symbol
}

// 4. Partially overlapping lower indexers
{
  declare const pl: PartialL;
  pl as PartialU; // ERROR: writing string into symbol violates boolean

  declare const pc: PartialCovL;
  pc as {readonly [k: boolean | symbol]: string}; // ERROR: number ~> string on symbol & extra bigint
}

// 5. Union key coverage and Flow covariant sub-dicts
{
  declare const ok: UnionCovOK;
  ok as {readonly [k: boolean | symbol]: number}; // OK: boolean | symbol covered by lower union

  declare const bad: UnionCovBad;
  bad as {readonly [k: boolean | symbol]: number}; // ERROR: string ~> number

  declare const covBad: FlowCovSubBad;
  covBad as {readonly [k: string]: number}; // ERROR: [number]: string ~> number
}

// 6. Extra uncovered lower dicts and missing upper dicts
{
  declare const numStr: NumStr;
  numStr as {readonly [index: number]: number}; // ERROR: extra [string] not covered by [number]

  declare const numOnlyRO: {readonly [index: number]: number};
  numOnlyRO as NumStrRO; // ERROR: missing [string]
}

// 7. Polarity mismatches
{
  declare const ro: ReadOnlyAB;
  ro as {writeonly [k: string]: string}; // ERROR: incompatible-variance

  declare const wo: WriteOnlyNumSym;
  wo as {readonly [k: string]: string}; // ERROR: incompatible-variance
}

// 8. Single-indexer path preserved
{
  declare const single: {[k: string]: number};
  single as {[k: string]: number}; // OK
  single as {[k: string]: string}; // ERROR: number vs string
}
