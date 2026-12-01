// As in TypeScript, an inferred type that doesn't fit the bound of its `infer` type is replaced by
// the bound, and the extends type is checked with that.
type Param<T> = T extends (x: infer U extends string) => void ? U : 'no';
declare const param: Param<(x: unknown) => void>;
param as string; // ok

type Elem<T> = T extends [infer U extends string] ? U : 'no';
declare const elem: Elem<[number]>;
elem as 'no'; // ok
