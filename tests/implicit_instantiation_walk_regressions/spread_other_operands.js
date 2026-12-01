// The props of the other operands of a spread whose reversal bounds a type parameter meet those of
// the argument, as subtyping checks them against the spread made with the solution.
declare function f<A, R>(x: {f: A, ...R}): A;
const a = f({f: 1, g: ''}); // ok
a as number;
a as string; // error

declare function g<A, R>(x: {f: A, ...R, f: number}, y: A): A;
g({f: 1, g: ''}, 'str') as string; // ok

type S = {f: number};
declare function h<A, R>(x: {f: A, ...S, ...R}, y: A): A;
h({f: 1}, 'str') as string; // ok
