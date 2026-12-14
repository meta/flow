import type {
  Elem,
  IncompABBC,
  NumStrBool,
  SpreadLeft,
  SpreadRightBadNum,
  SpreadRightOK,
  StrSym,
} from './spread_rest_defs';

// Spread preserves multiple indexers and checks overlapping value domains
{
  declare const left: SpreadLeft;
  declare const rightOK: SpreadRightOK;
  declare const rightBad: SpreadRightBadNum;

  const ok = {...left, ...rightOK};
  ok[0] as Elem; // OK
  ok['foo'] as Elem | string; // OK
  ok[0] as string; // ERROR: Elem ~> string

  const bad = {...left, ...rightBad}; // ERROR: number ~> Elem
  void bad;
}

// Overlap detection with generic bounds, branded intersections, template literals, and `${number}`
{
  declare const symKey: symbol;
  function goodGenericSpread<K extends string>(
    a: StrSym,
    b: {[k: K]: string},
  ) {
    const c = {...a, ...b}; // OK: K <: string is disjoint from symbol
    c['foo'] as string; // OK
    c[symKey] as number; // OK
  }
  function badGenericSpread<K extends string>(
    a: SpreadLeft,
    b: {[k: K]: string},
  ) {
    const c = {...a, ...b}; // ERROR: K <: string overlaps number, string ~> Elem
    void c;
  }
  void goodGenericSpread;
  void badGenericSpread;

  declare const numStr: NumStrBool;
  declare const branded: {[k: string & {...}]: boolean};
  declare const tmpl: {[k: `1${string}`]: boolean};
  const badBrand = {...numStr, ...branded}; // ERROR: boolean ~> number
  const badTmpl = {...numStr, ...tmpl}; // ERROR: boolean ~> number
  function badNanSpread<K extends `${number}`>(a: NumStrBool, b: {[k: K]: boolean}) {
    const badNan = {...a, ...b}; // ERROR: boolean ~> number
    void badNan;
  }
  void badBrand;
  void badTmpl;
  void badNanSpread;
}

// Object rest preserves multiple indexers and routes named destructured props via get_prop
{
  declare const left: SpreadLeft;
  const {'0': zero, foo, ...rest} = left;
  zero as Elem; // OK: '0' routes to [number]
  foo as Elem | string; // OK: 'foo' routes to [string]
  rest[1] as Elem; // OK: indexers preserved
  rest['bar'] as Elem | string; // OK
  rest[1] as string; // ERROR: Elem ~> string

  declare const incomp: IncompABBC;
  const {b, ...restIncomp} = incomp;
  b.a as number; // OK: incomparable overlapping indexers intersect
  b.b as string; // OK
  void restIncomp;
}
