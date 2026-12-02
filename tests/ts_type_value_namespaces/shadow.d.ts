import * as ns from './ns';

type Foo = string;

// TypeScript keeps types and values apart: a value does not shadow a type.
export declare namespace N {
  const Foo: number;
  type T = Foo; // string
}

// The head of a qualified type name is a namespace, not a value.
export declare namespace M {
  const ns: number;
  type T = ns.Readable; // Readable
}

// A parameter does not shadow a type either.
export declare function e1(Foo: number, x: Foo): Foo; // (number, string) => string
export function e2(Foo: number, x: Foo): Foo;
export type E3 = (Foo: number, x: Foo) => Foo;

// A class heritage clause is an expression, so it reads the value.
declare class BaseImpl {
  b: string;
}
type Base = number;
declare const Base: typeof BaseImpl;
export declare class Derived extends Base {}

// A function merged with a namespace names its types. Flow does not read the nested namespace
// `inner` here yet (prop-missing), as before this change; importers agree with this file.
export declare function fm(): void;
export declare namespace fm {
  namespace inner {
    const w: number;
    type T = string;
  }
}
export type FmT = fm.inner.T;
