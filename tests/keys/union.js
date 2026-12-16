/**
 * @format
 * @flow
 */

type A = {type: 'a', a: number, x: string};
type B = {type: 'b', b: number, x: string};

declare const k: keyof (A | B);
k as 'type' | 'x'; // ok
k as 'type'; // error: 'x' is a key too
'a' as keyof (A | B); // error: 'a' is not a key of B

type Without<T, U> = T extends U ? empty : T;
'type' as Without<keyof (A | B), 'x'>; // ok
'a' as Without<keyof (A | B), 'x'>; // error

type Select<T, K extends keyof T> = {[P in K]: T[P]};
declare const p: Select<A | B, Without<keyof (A | B), 'x'>>; // ok
p.type as 'a' | 'b'; // ok
p.a; // error

// `keyof` of `undefined`, `null`, and `unknown` is `empty`, alone or in a union regardless of order.
declare const kVoid: keyof void;
kVoid as empty; // ok
'a' as keyof void; // error

declare const kNull: keyof null;
kNull as empty; // ok
'a' as keyof null; // error

declare const kUnknown: keyof unknown;
kUnknown as empty; // ok
'a' as keyof unknown; // error

declare const kVoidFirst: keyof (void | A);
kVoidFirst as empty; // ok
'a' as keyof (void | A); // error

declare const kVoidSecond: keyof (A | void);
kVoidSecond as empty; // ok
'a' as keyof (A | void); // error

declare const kNullFirst: keyof (null | A);
kNullFirst as empty; // ok
'a' as keyof (null | A); // error

declare const kVoidAny: keyof (void | any);
kVoidAny as number; // ok: `any` in union yields `any` regardless of order
declare const kAnyVoid: keyof (any | void);
kAnyVoid as number; // ok

// Optional slots (`p?: T`, `x?: T`) have `empty` keys, matching `void | T`.
type OptObj = {p?: {a: number}};
declare const kOptProp: keyof OptObj['p'];
kOptProp as empty; // ok
'a' as keyof OptObj['p']; // error

function optionalParamKeys(x?: {a: number}) {
  declare const kOptParam: keyof typeof x;
  kOptParam as empty; // ok
}
