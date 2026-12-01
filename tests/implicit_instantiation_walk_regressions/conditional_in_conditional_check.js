// A conditional type that the check of another conditional type evaluates, here in its extends
// type, meets an intersection with the markers of its `infer` types open, although that check sees
// a placeholder as `mixed`.
declare const W: component(...props: {a: string});
declare const S: typeof W & {readonly Context: number};
type Props<T> = T extends component(...infer P extends {...}) ? P : empty;
type IsProps<X> = X extends Props<typeof S> ? true : false;
true as IsProps<{a: string}>; // ok
