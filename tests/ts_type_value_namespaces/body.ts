import {M} from './shadow';

type Foo = string;

export function f(Foo: number, x: Foo): Foo {
  return x;
}

export function g(): string {
  const Foo = 1;
  const y: Foo = '';
  return y;
}

export function h(Array: number): Array<string> {
  return [];
}

export function k(): void {
  const Qux = 1;
  const z: Qux = 1; // error: a value is not a type
}

// The file that declares a namespace and the files that import it agree.
declare namespace L {
  const Foo: number;
  type T = Foo; // string
}
export const l1: L.T = '';
export const l2: L.T = 1; // error: number ~> string

// A type read in a nested function leaves its value reads alone.
export function outer(): void {
  let M = 1;
  function inner(): void {
    const t: M.T = {r: ''};
    const r: number = M;
    M = 2;
  }
}

// A `typeof` in a binding's own annotation reads that binding, not an outer type of its name.
type Self = string;
export function selfRef(): void {
  const Self: typeof Self = 1; // error: recursive definition
}
