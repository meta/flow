// @flow

type Large = {
  a: number,
  b: number,
  c: number,
  d: number,
  e: number,
  f: number,
  g: number,
  h: number,
  i: number,
  j: number,
  k: number,
  l: number,
  m: number,
};

// 13 properties missing — should show first 10 + "... (3 more)"
({} as Large); // Error

// 3 properties missing — should show all 3 (no truncation)
({a: 1, b: 2, c: 3, d: 4, e: 5, f: 6, g: 7, h: 8, i: 9, j: 10} as Large); // Error

type LargeStr = {
  a: string,
  b: string,
  c: string,
  d: string,
  e: string,
  f: string,
  g: string,
  h: string,
  i: string,
  j: string,
  k: string,
  l: string,
  m: string,
};
declare const largeStr: LargeStr;

// 13 covariant incompatible properties — grouped with truncation
(largeStr as Readonly<Large>); // Error

// 13 invariant incompatible properties — truncated in message and explanation
(largeStr as Large); // Error

// Single failing covariant property on a large object keeps full detail
declare const oneBad: {
  a: string,
  b: number,
  c: number,
  d: number,
  e: number,
  f: number,
  g: number,
  h: number,
  i: number,
  j: number,
  k: number,
  l: number,
  m: number,
};
(oneBad as Readonly<Large>); // Error: detailed error on `a`

// Inline literal properties have distinct locations and stay individual
({
  a: '',
  b: '',
  c: '',
  d: '',
  e: '',
  f: '',
  g: 1,
  h: 1,
  i: 1,
  j: 1,
  k: 1,
  l: 1,
  m: 1,
} as Large); // 6 individual errors on a..f

// `as const` inline literals also keep per-line errors
({
  a: '',
  b: '',
  c: '',
  d: '',
  e: '',
  f: '',
  g: 1,
  h: 1,
  i: 1,
  j: 1,
  k: 1,
  l: 1,
  m: 1,
} as const as Readonly<Large>); // 6 individual errors on a..f

// Nested secondary errors and invariant explanations stay intact when 1 prop fails
type LargeNested = Readonly<{
  a: {readonly x: number, readonly y: number},
  b: Array<number>,
  c: number,
  d: number,
  e: number,
  f: number,
}>;
declare const badNestedObj: {
  a: {x: string, y: string},
  b: Array<number>,
  c: number,
  d: number,
  e: number,
  f: number,
};
(badNestedObj as LargeNested); // reports both a.x and a.y

declare const badNestedArr: {
  a: {readonly x: number, readonly y: number},
  b: Array<string>,
  c: number,
  d: number,
  e: number,
  f: number,
};
(badNestedArr as LargeNested); // reports invariant array explanation on b

// Type guard error code is preserved for grouped incompatible properties
declare function isReadonlyLarge(x: Readonly<LargeStr>): x is Readonly<Large>; // incompatible-type-guard
