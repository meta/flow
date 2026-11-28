declare function f<T extends string>(t: T): void;

declare const v1: typeof f extends (v: unknown) => void ? true : false;
v1 as false; // ok
v1 as empty; // error: false ~> empty

declare const v2: typeof f extends (v: string) => void ? true : false;
v2 as true; // ok
v2 as empty; // error: true ~> empty

declare const v3: typeof f extends (v: number) => void ? true : false;
v3 as false; // ok
v3 as empty; // error: false ~> empty

declare const v4: typeof f extends (v: infer V) => void ? V : false;
v4 as string; // ok
v4 as empty; // error: string ~> empty

// A type parameter is pinned to its bound, which may mention the type parameters before it.
type Getter<in D> = (v: D) => unknown;
declare function g<T extends interface {}, G extends ReadonlyArray<Getter<T>>>(x: T, g: G): G;
declare const v5: typeof g extends (...args: ReadonlyArray<empty>) => infer R ? R : false;
v5 as ReadonlyArray<Getter<interface {}>>; // ok
v5 as empty; // error: ReadonlyArray ~> empty
