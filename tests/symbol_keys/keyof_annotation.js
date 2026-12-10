// `keyof` over a `symbol` indexer in an annotation position is computed
// through annotation/signature inference (a distinct path from the checker's
// dispatch). The symbol indexer key must be included as the symbol type itself,
// not stringified, so this agrees with the dispatch path.
import type {IndexedI, IndexedC, SKey} from './keys';

declare const key: keyof {[key: symbol]: number};

key as symbol; // OK: the symbol indexer key is included, not stringified
key as string; // ERROR: the key is `symbol`, not a string

// An interface and a `declare class` reach annotation inference through a
// different arm than an object type, so each needs its own case.
declare const ikey: keyof IndexedI;
ikey as symbol; // OK
ikey as string; // ERROR: the key is `symbol`, not a string

declare const ckey: keyof IndexedC;
ckey as symbol; // OK
ckey as string; // ERROR: the key is `symbol`, not a string

// The indexer key can also be written as a cross-module alias rather than a
// bare `symbol`, so it arrives behind an annotation.
declare const akey: keyof {[k: SKey]: number};
akey as symbol; // OK
akey as string; // ERROR: the key is `symbol`, not a string
