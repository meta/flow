// An interface implements nothing, so it has no abstract members to implement.

abstract class A {
  abstract m(): void;
}
interface B {
  b: number;
}

interface I extends A {} // OK
interface J extends A, B {} // OK
