// A function annotated with an intersection of signatures takes its contextual signature as tsc's
// `getContextualCallSignature` does: the signatures that take as many parameters as the function
// requires; one of them if one is left, else their combination if none is generic, else none.

declare function pick<T>(): T;

// Only the second signature takes two parameters: `pick()` returns `number`, as in tsc.
type Two = ((x: string) => string) & ((x: string, y: string) => number);
const two: Two = (x: string, y: string) => pick(); // error: not a `(x: string) => string`

// Two non-generic signatures combine: `pick()` returns `{a: number} & {b: string}`, as in tsc.
type Same = ((x: string) => {a: number}) & ((x: number) => {b: string});
const same: Same = (x: unknown) => pick(); // ok

// A generic signature among them: no contextual signature, as in tsc, so `toPlain(v)` is not
// inferred from the last signature.
type A = {a: number};
type B = {b: string};
declare function toPlain<T extends A | B>(v: unknown): T;
type Conv = ((v: A) => A) & ((v: B) => B) & (<T extends {...}>(v: T) => T);
const conv: Conv = (v: unknown) => {
  // $FlowFixMe[incompatible-type]
  return toPlain(v);
};

// Known gap: tsc combines generic signatures whose type parameters are identical, so `pick()`
// returns `Array<T> & Set<T>` there and the assignment is fine; Flow gives them no contextual
// signature, and `pick()` returns `unknown`.
type SameGeneric = (<T>(x: T) => Array<T>) & (<T>(x: T) => Set<T>);
const sameGeneric: SameGeneric = x => pick(); // error (tsc: ok)
