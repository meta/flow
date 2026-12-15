type Id<X> = X;

// A bound that expands into itself
type H<X> = Id<H<X>> & {a: 1, ...};
function spread<T extends H<number>>(x: T) {
  const y = {...x};
}
function readOnly<T extends H<number>>(x: T) {
  declare const r: Readonly<T>;
}

// A bound known through a `keyof` bound of its own
type Obj = {a: 1, b: 2};
function keys<K extends keyof Obj, T extends Id<K>>(x: T) {
  x as keyof {a: 1}; // error
  x.m(); // error
}
declare opaque type C<U>: U;
function opaqueKeys<T extends C<keyof Obj>>(x: T) {
  x as keyof {a: 1}; // error
}
// A bound known through the keys of an index signature keyed by an intersection
function brandedKeys<K extends keyof {[k: string & {brand: 1}]: number}>(x: K) {
  x as number; // error
}

// Nested opaque bounds
declare opaque type C3<out U extends {...}>: U;
declare opaque type B3<out U extends {...}>: C3<U>;
declare opaque type A3<out U extends {...}>: B3<U>;
function nestedOpaque<T extends A3<Readonly<{dotslash: string, a: number}>>>(
  x: T,
) {
  const {a, ...rest} = x;
  rest.dotslash as string;
  rest.dotslash as empty; // error
}
