// Inside `C<P>`, `C<P>` is the evaluation that is running, so the stuck conditional type it gives is
// met again within its own upper bound, which `keyof` and `Readonly` walk. TypeScript accepts these.
type C<X> = X extends [infer P] ? (P extends 1 ? keyof C<P> : Readonly<C<P>>) : never; // OK
type CPartial<X> = X extends {t: infer P} ? (P extends 1 ? Partial<CPartial<P>> : keyof CPartial<P>) : never; // OK
type CElement<X> = X extends [infer P] ? (P extends 1 ? keyof CElement<P> : CElement<P>[number]) : never; // OK
function c<X>(x: C<X>): unknown {
  return x; // OK
}

// Different evaluations of one conditional type, each stuck, nested in each other's upper bounds:
// the errors deep in them are still reported, as TypeScript reports them.
type Wrap<T, N> = N extends [unknown, ...infer R] ? (T extends string ? Wrap<T, R> : number) : boolean;
function wrap<X>(x: Wrap<X, [0, 0, 0, 0, 0]>): string | number {
  return x; // ERROR: `boolean` five levels deep
}
type WrapObject<T, N> = N extends [unknown, ...infer R]
  ? (T extends string ? {a: WrapObject<T, R>} : number)
  : boolean;
function wrapObject<X>(
  x: WrapObject<X, [0, 0, 0, 0, 0]>,
): {a: {a: {a: {a: {a: string} | number} | number} | number} | number} | number {
  return x; // ERROR: `boolean` five levels deep
}

// Different conditional types nested in each other's upper bounds.
function chain<A>(
  a: A extends 0 ? 0 : A extends 1 ? 1 : A extends 2 ? 2 : A extends 3 ? 3 : 'x',
): number {
  return a; // ERROR: `'x'`
}
