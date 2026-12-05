import type {
  MultiIncomparable,
  MultiMixedPolarity,
  MultiNumStr,
  MultiNumSym,
  MultiOpaqueKeys,
  MultiWithGenericKey,
  MultiWithNumGenericKey,
  MultiWriteOnlyAndNeutral,
  MultiWriteOnlyAndNeutralNumStr,
  MultiWriteOnlyAndReadOnly,
} from './lookup_defs';

// Named property lookup: most-specific indexer selection & named prop precedence
{
  declare const o: MultiNumStr;
  o.named as boolean; // OK: named prop wins over indexers
  o.named as string; // ERROR: boolean ~> string
  o[0] as number; // OK: [number] is more specific than [string]
  o['0'] as number; // OK: numeric string key matches [number]
  o[0] as string; // ERROR: number ~> string
  o.foo as string; // OK: falls back to [string]
  o['foo'] as string; // OK
  o.foo as number; // ERROR: string ~> number
}

// Named property lookup: incomparable matching indexers intersect values
{
  declare const o: MultiIncomparable;
  o['a'].a as number; // OK
  o['a'].b; // ERROR: property `b` missing on `{a: number, ...}`
  o['c'].b as string; // OK
  o['c'].a; // ERROR: property `a` missing on `{b: string, ...}`
  o['b'].a as number; // OK: intersected `{a: number, ...} & {b: string, ...}`
  o['b'].b as string; // OK
  o['b'].c; // ERROR: property `c` missing on both
  o['d']; // ERROR: prop-missing (NoMatch)
}

// Named property lookup: NoMatch on disjoint indexers
{
  declare const o: MultiNumSym;
  o[0] as number; // OK
  o.foo; // ERROR: prop-missing
}

// Mixed polarities on incomparable matching indexers
{
  declare const o: MultiMixedPolarity;
  o['b'].a as number; // OK: readable intersection
  o['b'].b as string; // OK
  o['b'] = {a: 1, b: 'x'}; // ERROR: cannot write because one matching indexer is readonly

  declare const w: MultiWriteOnlyAndNeutral;
  w['b'].b as string; // OK: read comes from readable indexer
  w['b'].a; // ERROR: property `a` missing on `{b: string, ...}` (write-only excluded from read)
  w['b'] = {a: 1, b: 'x'}; // OK: write accepts intersection
  w['b'] = {b: 'x'}; // ERROR: missing `a` for write intersection
}

// Computed property lookup: Specific, AnyKey, CoveredByUnion, Unresolved, NoMatch
{
  declare const numStr: MultiNumStr;
  declare const numSym: MultiNumSym;
  declare const n: number;
  declare const s: string;
  declare const sym: symbol;
  declare const anyKey: any;
  declare const numOrSym: number | symbol;
  declare const boolKey: boolean;

  // Specific
  numStr[n] as number; // OK
  numStr[n] as string; // ERROR
  numStr[s] as string; // OK
  numStr[s] as number; // ERROR
  numSym[sym] as string; // OK

  // AnyKey: unions reads and writes
  numStr[anyKey] as number | string; // OK
  numStr[anyKey] as number; // ERROR: string ~> number
  numStr[anyKey] = 1; // OK
  numStr[anyKey] = 'x'; // OK
  numStr[anyKey] = true; // ERROR: boolean ~> number | string

  // CoveredByUnion: union key spanning multiple indexers unions reads & intersects writes
  numSym[numOrSym] as number | string; // OK
  numSym[numOrSym] as number; // ERROR: string ~> number
  numSym[numOrSym] = 1; // ERROR: write requires number & string

  // CoveredByUnion with write-only/readonly candidates rejects unsafe reads and writes
  declare const writeAndRead: MultiWriteOnlyAndReadOnly;
  declare const numOrA: number | 'a';
  writeAndRead[numOrA]; // ERROR: cannot-read (number indexer is write-only)
  writeAndRead[numOrA] = 'x'; // ERROR: cannot-write (string indexer is readonly)

  declare const writeAndNeutral: MultiWriteOnlyAndNeutralNumStr;
  writeAndNeutral[numOrA]; // ERROR: cannot-read (number indexer is write-only)
  writeAndNeutral[numOrA] = 'x'; // ERROR: string ~> boolean (write intersects string & boolean)

  // NoMatch: checks key against union of indexer keys
  numSym[boolKey]; // ERROR: boolean ~> number | symbol

  // Unresolved key tvar: unions reads, intersects writes, checks key against candidate union
  function withUnresolvedKey<T>(k: T): number | string {
    return numStr[k]; // ERROR: T ~> number | string
  }
  function checkUnresolvedWrite(cond: boolean) {
    let k;
    if (cond) {
      k = 0;
    } else {
      k = 'foo';
    }
    numStr[k] as number | string; // OK
    numStr[k] = 1; // ERROR: number ~> string (write intersects candidates)
  }
}

// Generic indexer key alongside resolved indexer key
{
  function withGenericDict<K>(o: MultiWithGenericKey<K>, k: K) {
    o['foo'] as number | string; // OK: K might instantiate to 'foo'
    o['foo'] as number; // ERROR: string ~> number
    o['foo'] = 1; // ERROR: number ~> string
    o[k] as string; // OK: exact generic key matches [key: K]
  }

  function withNumGenericDict<K extends number>(o: MultiWithNumGenericKey<K>, k: K) {
    o['foo'] as number; // OK: 'foo' cannot overlap K's bound (number)
    o['0'] as number | string; // OK: '0' overlaps K's bound (number)
    o['0'] as number; // ERROR: string ~> number
    o[k] as string; // OK: K is strictly more specific than string
  }
}

// Annotation-inference path (exporting unannotated property lookups from multi-indexer objects)
declare const exportedNumStr: MultiNumStr;
export const inferredNum = exportedNumStr[0];
export const inferredNumStrLit = exportedNumStr['0' as const];
export const inferredStr = exportedNumStr.foo;
declare const exportedIncomp: MultiIncomparable;
export const inferredIncomp = exportedIncomp.b;
declare const exportedOpaque: MultiOpaqueKeys;
export const inferredOpaque = exportedOpaque.foo;
