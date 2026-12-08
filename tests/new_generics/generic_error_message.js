import * as React from 'react';

class Base {
  m(p: this): void {}
  f() {
    this.m(this); // ok
    this.m(new Base()); // error: Base incompatible with this
    this.m(1); // error: 1 incompatible with this
  }
}

class Sub extends Base {
  m(p: Sub): void {
    super.m(p); // error: Sub incompatible with this
  }
}

function testExactGeneric<T extends {a: number}>(): $Exact<T> {
  return {a: 1}; // error: incompatible with $Exact<T>
}

function testMappedArrGeneric<T extends [number, string]>(): {
  [K in keyof T]: number,
} {
  return [1, 2]; // error: incompatible with [number, number] (not ?)
}

function testChainedGenerics<
  A extends {a: number},
  B extends A,
  C extends {b: string},
>(Comp: React.ComponentType<B>): {
  ro: Readonly<B>,
  exact: $Exact<B>,
  partial: Partial<B>,
  req: Required<B>,
  roSpread: Readonly<{...A, ...C}>,
  el: React.Node,
} {
  return {
    ro: {a: 1}, // error: incompatible with Readonly<B>
    exact: {a: 1}, // error: incompatible with $Exact<B>
    partial: {}, // error: incompatible with Partial<B>
    req: {a: 1}, // error: incompatible with Required<B>
    roSpread: {a: 1, b: 'x'}, // error: incompatible with Readonly<{...A, ...C, ...}>
    el: <Comp a={1} />, // error: incompatible with B
  };
}
