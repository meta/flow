// The props of the other operands of a spread whose reversal bounds a type parameter meet those of
// the argument, as subtyping checks them against the spread made with the solution.
declare function f<A, R>(x: {f: A, ...R}): A;
const a = f({f: 1, g: ''}); // error
a as number;
a as string;
