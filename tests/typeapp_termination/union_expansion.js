type C<T> = C<T | number> | null;
var x : C<number> = 0;

// A destructor on a type parameter whose bound keeps growing terminates.
type Id<X> = X;
type D<X> = Id<D<Array<X>>> | {a: 1};
function f<T extends D<number>>(y: Readonly<T>): Readonly<T> {
  y.a as 2; // error
  return {a: 1}; // error
}
