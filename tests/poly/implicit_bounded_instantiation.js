class Base {}
class Middle extends Base {}
class Child extends Middle {}

class C<T extends Middle = Middle> {
  meth(a: T): T {
    return a;
  }
}

// T is implicitly (bounded by) Middle in constructor call if not provided.
// Explicit type arg is required in annotation - here a wildcard captures it.
var a = new C();

a.meth(new Middle());
a.meth(new Child());
a.meth(42); // Error: number ~> Middle
a.meth(new Base()); // Error: Base ~> Middle

// F-bounded class used outside a call instantiates with its bounds without failing the bound check
class FBounded<T extends FBounded<T>> {
  x: T;
}
declare const v: unknown;
FBounded.prototype; // OK
v instanceof FBounded; // OK

// Non-call use of a polymorphic prototype instantiates T to its bound (`unknown`), not `empty`
Array.prototype.concat([1], [2]) as Array<number>; // Error: Array<unknown> ~> Array<number>
