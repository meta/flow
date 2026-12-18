// A super known only through a generic bound or an opaque supertype is
// walked for the abstract members it declares.

abstract class A {
  abstract m(): number;
}

function f<I extends A>(B: Class<I>) {
  class C extends B {} // ERROR: m not implemented

  class D extends B {
    m(): number {
      return super.m(); // ERROR: abstract super call
    }
  }
}

declare opaque type O: A;
declare const OB: Class<O>;

class E extends OB {} // ERROR: m not implemented
