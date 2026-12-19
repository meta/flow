// `new` evaluates to the constructor's return when it is object-like, and to
// the instance otherwise

declare class MaybeObject {
  constructor(): {x: number} | void;
  m: number;
}
new MaybeObject() as {x: number} | MaybeObject;
new MaybeObject() as number; // error x2

declare class AnyReturn {
  constructor(): any;
}
new AnyReturn() as number;

// The whole intersection is returned.
declare class ExtraZ {
  z: string;
}
declare class Intersection {
  constructor(): {x: number} & ExtraZ;
}
new Intersection() as {x: number};
new Intersection() as ExtraZ;
new Intersection() as number; // error

declare class NumberFirst {
  constructor(): number & {x: number};
}
new NumberFirst() as NumberFirst;
new NumberFirst() as number; // error

declare class FunctionReturn {
  constructor(): () => void;
}
new FunctionReturn() as () => void;
new FunctionReturn() as number; // error

declare class StringReturn {
  constructor(): string;
}
new StringReturn() as StringReturn;
new StringReturn() as string; // error

declare class Generic<T> {
  constructor(): T;
}
new Generic<{q: number}>() as {q: number};
new Generic<string>() as Generic<string>;

// The constructor's return doesn't constrain implicitly instantiated type arguments
declare class Inferred<T> {
  constructor(f: (x: T) => void): T;
}
const inferred = new Inferred((x: string) => {});
inferred as Inferred<string>;
declare class Defaulted<T = string> {
  constructor(): T;
}
const defaulted = new Defaulted();
defaulted as Defaulted<string>;
declare class Contravariant<in T> {
  constructor(x: T): T;
  m(x: T): void;
}
const contravariant = new Contravariant(1);
contravariant as Contravariant<number>;
declare class MaybeInferred<T> {
  constructor(f: (x: T) => void): ?T;
}
const maybeInferred = new MaybeInferred((x: string) => {});
maybeInferred as MaybeInferred<string>;

type N = (x: number) => number;
type S = (x: string) => string;
declare class NS {
  constructor(): N & S;
}
declare class SN {
  constructor(): S & N;
}
(new NS())('ok') as string;
(new SN())('ok') as string;
(new NS())(1) as number;
(new SN())(1) as number;
(new NS())(false); // error: neither overload accepts a boolean

declare class NumberLast {
  constructor(): {x: number} & number;
}
new NumberLast() as NumberLast;

new Generic<Array<number>>() as Array<number>;
new Generic<N & (<T>(x: T) => T)>()('ok') as string;
new Generic<N & ?S>()(1) as number;
new Generic<{x: number} & unknown>().x as number;

interface Brand {readonly tag: string}
declare class MaybeBranded {
  constructor(): (string | {x: number, ...}) & Brand;
  own: number;
}
new MaybeBranded().own; // error: may return the object
new MaybeBranded().tag; // error: may return the instance
new Generic<(?N) & (?S)>()?.(1); // error: null is possible in both members

// Refining unknown doesn't introduce a primitive return alternative.
new Generic<NonNullable<unknown> & {x: number}>().x as number;
new Generic<{x: number} & NonNullable<unknown>>().x as number;
function refined(x: unknown) {
  if (x !== null) new Generic<(typeof x) & {x: number}>().x as number;
  if (x !== undefined) new Generic<(typeof x) & {x: number}>().x as number;
  if (x) new Generic<(typeof x) & {x: number}>().x as number;
  if (typeof x === 'function') {
    new Generic<(typeof x) & {x: number}>().x as number;
    new Returns<typeof x>(x).own; // error: a function overrides the instance
  }
}

type M = NonNullable<unknown>;
declare class Returns<T> { constructor(x: T): T; own: number; }
new Returns<(M | null) & (M | void)>({}).own; // error: an object can override the instance
new Returns<(M | string) & M>({}).own; // error: an object can override the instance
