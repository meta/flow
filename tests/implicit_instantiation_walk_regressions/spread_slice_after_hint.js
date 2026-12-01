// The props of the other operands of a spread whose reversal bounds a type parameter meet those of
// the argument after the hint, as subtyping checks them against the spread made with the solution.
type Variant<T, E> = Readonly<{type: T, ...E}>;
type Config<T, E> = Readonly<{
  get: () => Variant<T, E>,
  set: (v: Variant<T, E>) => void,
}>;
declare function create<T extends string, E>(v: Variant<T, E>): Config<T, E>;
declare const variant: Readonly<{type: 'a', extra?: number}>;
create(variant) as Config<'a' | 'b', {extra?: number}>;
