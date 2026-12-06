import type {DerivedWithStringIndexer} from './lookup_defs';

// Base interface with multi-indexer including unresolved key must not emit spurious
// errors when a derived interface already matched a fallback indexer.
{
  function readDerivedShadowedBase<T>(
    mk: () => DerivedWithStringIndexer<T>,
  ): string {
    const x = mk();
    return x['foo']; // OK: derived [name: string]: string wins without erroring on base's [key: T]
  }
  declare const dNum: DerivedWithStringIndexer<number>;
  readDerivedShadowedBase(() => dNum) as string; // OK
  dNum[0] as number; // OK: base's [index: number]: number is more specific than derived's [name: string]: string
}
