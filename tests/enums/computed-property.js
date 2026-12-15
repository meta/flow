enum E {
  A,
  B,
}

const o = {
  [E.A]: 0, // OK
};

o as {[key: E]: number}; // OK
o[E.A] as number; // OK
o[E.B] = 1; // OK

o as {A: number, ...}; // ERROR
o[E.A] as empty; // ERROR
o['A']; // ERROR

const spread = {...o, [E.B]: 1}; // OK
spread as {[key: E]: number}; // OK

const err_spread_1 = {A: 1, ...o}; // ERROR
declare const s: string;
const err_spread_2 = {...o, [s]: 1}; // ERROR

// Object.key still results in `string`
const k = Object.keys(o);
k as ReadonlyArray<string>; // OK
k as ReadonlyArray<E>; // ERROR

import {E as ImportedE} from './export';

declare function emit<K extends keyof {A: [number]}>(
  k: K,
  cb: (...args: {A: [number]}[K]) => void,
): void;
emit(
  ImportedE.A, // ERROR: incompatible-type + invalid-computed-prop anchored here
  () => {},
);

type BadIndexed = {A: number}[ImportedE]; // ERROR: invalid-computed-prop anchored on ImportedE
type BadOptIndexed = {A: number}?.[ImportedE]; // ERROR: invalid-computed-prop anchored on ImportedE

// Indirectly inferred K (from Box<K>) preserves the original same-file key loc.
opaque type KeyBox<K> = {k: K};
declare function mkKeyBox<K>(k: K): KeyBox<K>;
declare function readKeyBox<K>(b: KeyBox<K>): {A: number}[K];
const dynKeyBox = mkKeyBox(`dyn_${s}`);
readKeyBox(dynKeyBox); // ERROR: anchored on template literal above, not call
