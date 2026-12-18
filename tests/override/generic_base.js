// A base class known only through a generic bound is walked for the members
// it declares.

class Base {
  x(): void {}
}

function f<I extends Base>(B: Class<I>) {
  class C extends B {
    override x(): void {} // OK
    override y(): void {} // ERROR: not in `Base`
  }
}
