class A<X, Y, Z> {}
class B extends A<string, number, boolean> {}
class C<X, Y, Z> extends B {}

var c: C<number, string, Array<boolean>> = new C; // none of the type args matter
var a: A<string, number, Array<boolean>> = c; // the third type arg is incorrect

// Supers that apply the classes to ever larger type args go around a cycle, which the search for
// `A` stops going around.
declare class D<X> extends E<Array<X>> {}
declare class E<X> extends D<Array<X>> {}
declare const d: D<string>;
d as E<string>; // the type arg is incorrect
d as A<string, number, boolean>;
