//@flow

declare opaque type A;
declare opaque type B;
declare opaque type C;

function f1<X extends A & B, Y extends X & C>(x: X, y: Y) {
  x as A & B;
  x as A;
  x as X;
  y as X;
  x as A & B & C; // nope
}

function f2<X extends {readonly a: number, ...} & {readonly b: string, ...}>(x: X) {
  x as X & {readonly a: number, ...};
  x as X & {readonly c: number, ...}; // nope
}
