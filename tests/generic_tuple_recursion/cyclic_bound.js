// Inside `C<P>`, `C<P>` is the evaluation that is running, so the stuck conditional type it gives is
// met again within its own upper bound, which `$Exact`, `keyof`, `Partial` and indexed access walk.
type C<X> = X extends [infer P] ? (P extends 1 ? C<P> : $Exact<C<P>>) : {a: 2}; // OK
type CPartial<X> = X extends {t: infer P} ? (P extends 1 ? keyof CPartial<P> : Partial<CPartial<P>>) : {a: 2}; // OK
type CIndexed<X> = X extends [infer P] ? (P extends 1 ? CIndexed<P>?.['a'] : keyof CIndexed<P>) : {a: 2}; // OK
function c<X>(x: C<X>): unknown {
  return x; // OK
}
