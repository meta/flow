declare const OBJ: {a: string, ...};

declare const works1: {...} | void;
declare const works2: {...} | void | void;
declare const works3: {...} | (void | void);

({...OBJ, ...works1}); // error: cannot-spread-inexact
({...OBJ, ...works2}); // error: cannot-spread-inexact
({...OBJ, ...works3}); // error: cannot-spread-inexact

type A   = { t: 'a', ... };
type BC  = { t: 'b', ... } | { t: 'c', ... };
type ABC = { t: 'a', ... } | { t: 'b', ... } | { t: 'c', ... };

declare const x1: ABC;
declare const x2: A | BC;
const o1: BC = { ...x1 }; // errors
const o2: BC = { ...x2 }; // errors

type P = {p: number};
type Q = {q: string};
declare const unionInIntersection: (P | null | void) & Q;
({...unionInIntersection}).q as string; // ok
type Id<T> = T;
declare const unionInUnion: Q | Id<P | null>;
({...unionInUnion}) as {p?: number}; // error: `q` is extra
type Inter<A, B> = A & B;
declare const intersectionInUnion: Q | Inter<P, {r?: boolean, ...}>;
({...intersectionInUnion}) as {p?: number, r?: boolean}; // error: `q` is extra
declare const maybeOfIntersection: ?Inter<P, {q?: string, ...}>;
({...maybeOfIntersection}).p as number; // error: no `p` when it is null
declare const intersectionOfMaybe: ?P & Q;
({...intersectionOfMaybe}).q as string; // ok
type MaybeOf<T> = ?T;
declare const unionWithMaybe: Q | MaybeOf<P>;
({...unionWithMaybe}) as {p?: number}; // error: `q` is extra
// `(A | B) & (A | B)` is `A | B`, as in tsc.
type AorB = {a: 1} | {b: 1};
declare const spreadOfTwice: {...(AorB & AorB)};
spreadOfTwice as {...AorB}; // ok
declare const readOnlyOfTwice: Readonly<AorB & AorB>;
readOnlyOfTwice as Readonly<AorB>; // ok
// tsc accepts the TypeScript form of each of these.
type IdAndA = {id?: string} & ({a?: void} | {a: string});
declare const spreadOfNested: {...(IdAndA & {other?: number})};
spreadOfNested.other as ?number; // ok
declare const readOnlyOfNested: Readonly<IdAndA & {other?: number}>;
readOnlyOfNested.other as ?number; // ok
declare const ComponentOfNested: component(...(IdAndA & {other?: number}));
ComponentOfNested as component(other: number); // ok
type Mapped<T> = {[K in keyof T]: T[K]};
declare const mappedOfNested: Mapped<IdAndA & {other?: number}>;
mappedOfNested.other as ?number; // ok
