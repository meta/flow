// A type parameter distributes over the union that its bound evaluates to, as over a union written
// as its bound.
type Props<C> = C extends (props: infer P) => unknown ? P : empty;
type Defs = {f: ((props: {a: string}) => void) | ((props: {b: number}) => void)};
function f<C extends Defs['f']>(props: Props<C>) {
  props as {a: string} | {b: number}; // ok
  props as {a: string, ...}; // error: {b: number} ~> {a: string, ...}
}
