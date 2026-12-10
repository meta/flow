// Repositioning a `FullyResolved` tvar inside speculation must stay in the
// enclosing speculative environment instead of leaking errors.
type Prop<N extends {}> = N['missing'];
interface Check<X extends string> {
  m: X;
}

type Pass<N extends {}> = Check<Prop<N> & ('a' | 'b')>; // ok
type Fail<N extends {}> = Check<Prop<N> & number>; // error: incompatible with string

function passVal<N extends {}>(x: Prop<N> & {a: string}): {a: string} {
  return x; // ok
}

function failVal<N extends {}>(x: Prop<N> & {a: number}): {a: string} {
  return x; // error: incompatible with {a: string}
}
