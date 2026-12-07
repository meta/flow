// A conditional type kept abstract in a branch of another one is a subtype of a union that its
// branches are subtypes of, as a conditional type that is not nested is.
function single<X>(x: X extends 1 ? 1 : 0): 0 | 1 | 2 {
  return x; // ok
}
function nested<X, Y>(x: X extends 0 ? (Y extends 1 ? 1 : 0) : 2): 0 | 1 | 2 {
  return x; // ok
}
function nestedWider<X, Y>(x: X extends 0 ? (Y extends 1 ? 1 : 0) : 2): 0 | 1 | 2 | 3 {
  return x; // ok
}
function nestedBad<X, Y>(x: X extends 0 ? (Y extends 1 ? 1 : 0) : 2): 0 | 2 {
  return x; // error: 1 ~> 0 | 2
}
type D<T> = T extends [infer H, ...infer R] ? (H extends 1 ? 1 : 0) : 2;
function alias<X>(x: D<X>): 0 | 1 | 2 {
  return x; // ok
}
