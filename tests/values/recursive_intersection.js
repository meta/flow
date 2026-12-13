type Id<X> = X;
type H<X> = Id<H<X>> & {a: 1, ...};
declare const x: Values<H<string>>;
x as empty; // ERROR
