// Reduced from react-hook-form's `NumericKeys` (`dist/types/path/common.d.ts`). Solving `I` of
// `U2I` evaluates the conditional types in its argument for the first time, and the inner one
// can't be decided while `T` is generic.

type U2I<U> = (U extends any ? (_: U) => any : empty) extends (_: infer I) => any ? I : empty;
type IsTuple<T extends ReadonlyArray<any>> = number extends T['length'] ? false : true;
export type NumericKeys<T extends {...}> = U2I<
  T extends ReadonlyArray<any> ? IsTuple<T> extends true ? [1] : [2] : [3],
>[empty]; // ok
