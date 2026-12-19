class C {
  C() { }
  foo() { }
  static bar() { }
  qux() { this.constructor.x; }
}
C.x;
(new C).foo.x; // error
C.bar.x; // error
C.bar[{a: 1}]; // error

import {Foo} from './exports_optional_prop';
const foo = new Foo();
foo.bar() as string; // error, could be undefined

function f(x: Foo) {
  x.bar() as string; // error. caused by `f(foo)`; annotate x to track it down.
}
f(foo);

import {A, D} from './exports_methods';
A.f.x; // error
D.f.x; // error
