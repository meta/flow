// @flow

// This test times out quite reliably without the OpenT indirection in
// Implicit_instantiation.instantiate_poly_with_subst_map

interface $Iterator_<out Yield,out Return,in Next> {
  [Symbol.iterator](): $Iterator_<Yield,Return,Next>;
}

type Iterator_<out T> = $Iterator_<T,void,void>;

interface $Iterable_<out Yield,out Return,in Next> {
  [Symbol.iterator](): $Iterator<Yield,Return,Next>;
}

type Iterable_<out T> = $Iterable_<T,void,void>;

declare class $CustomReadOnlyMap<K, out V> {
  [Symbol.iterator](): Iterator_<[K, V]>;
}

declare class Map<K, V> extends $CustomReadOnlyMap<K, V> {
  [Symbol.iterator](): Iterator_<[K, V]>;
  constructor(iterable: Iterable_<[K, V]>): void;
}

declare const n: number;

const m0 = new Map([[n, '123']]);
const m1 = new Map([[n, m0]]);
const m2 = new Map([[n, m1]]);
const m3 = new Map([[n, m2]]);
const m4 = new Map([[n, m3]]);
const m5 = new Map([[n, m4]]);
const m6 = new Map([[n, m5]]);
const m7 = new Map([[n, m6]]);
const m8 = new Map([[n, m7]]);
const m9 = new Map([[n, m8]]);
const m10 = new Map([[n, m9]]);
