// `import X = A.B.C` aliases every meaning of the entity `A.B.C`: its value, its type, or both.

declare function test(name: string, fn?: TestFn): void;
declare namespace test {
  interface TestFn {
    (done: () => void): void;
  }
  const timeout: number;
}
// A type and a value of a namespace merged into a function, one of whose parameters names the
// alias.
import TestFn = test.TestFn;
import timeout = test.timeout;

declare namespace Outer {
  namespace Inner {
    const value: string;
    type T = number;
    class C {
      x: number;
    }
  }
}
import value = Outer.Inner.value;
import T = Outer.Inner.T;
import C = Outer.Inner.C;
import Inner = Outer.Inner;

declare function inspect(x: unknown): string;
declare namespace inspect {
  const custom: unique symbol;
}
import _inspect = inspect;

declare const local: {f(): number};
import localAlias = local;

interface Shape {
  a: number;
}
import ShapeAlias = Shape;

declare namespace finished {
  import __promisify__ = Outer.Inner.value;
  export {__promisify__};
}

export import exportedValue = Outer.Inner.value;
export import ExportedT = Outer.Inner.T;
export import ExportedC = Outer.Inner.C;
export import ExportedShape = Shape;
export import ExportedInner = Outer.Inner;
export {timeout, Inner, finished};

test('name', done => done());
const fn: TestFn = done => done();
const n: number = timeout;
const s: string = value;
const t: T = 1;
const c: C = new C();
const x: number = c.x;
const inner: Inner.T = 2;
const innerC: Inner.C = new Inner.C();
const inspected: string = _inspect(1);
const custom: typeof _inspect.custom = inspect.custom;
const f: number = localAlias.f();
const shape: ShapeAlias = {a: 1};
const promisified: string = finished.__promisify__;

const badTimeout: string = timeout; // ERROR
const badT: T = 's'; // ERROR
const badShape: ShapeAlias = {a: 's'}; // ERROR
declare const badValueType: typeof value extends string ? value : never; // ERROR
