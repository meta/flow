import type * as Defs from './resolved_keys_defs';

declare const expAliasKey: Defs.ExportedAliasKey;
expAliasKey['a']; // error: prop-missing
declare const expAliasMulti: Defs.ExportedAliasMulti;
expAliasMulti['a'] as string; // ok: [key: LocalLit] ignored, falls through to [key: string]
declare const expAliasLitOrNum: Defs.ExportedAliasLitOrNum;
expAliasLitOrNum[1] as string; // ok: `[key: number]` is kept
expAliasLitOrNum['a']; // error: prop-missing
declare const expKeyofKey: Defs.ExportedKeyofKey;
expKeyofKey['a']; // error: prop-missing
declare const expAliasGeneric: Defs.ExportedAliasGeneric<boolean>;
expAliasGeneric['a']; // error: prop-missing
declare const expStrKey: Defs.ExportedStrKey;
expStrKey['a'] as number; // ok
declare const expIndexedKeyed: Defs.ExportedIndexedKeyed;
expIndexedKeyed[1] as number; // ok: `[key: number]` is kept
expIndexedKeyed.lit; // error: prop-missing
type IndexedKeyedHere = {[key: Defs.ExportedIndexedKey]: number}; // error
declare const indexedKeyedHere: IndexedKeyedHere;
indexedKeyedHere[1] as number; // ok: `[key: number]` is kept
indexedKeyedHere.lit; // error: prop-missing
declare const expSelfTyped: Defs.ExportedSelfTyped;
expSelfTyped.foo as number; // ok: the cycle makes the key `any`

declare const expAliasSpread: Defs.ExportedAliasSpread;
expAliasSpread.foo as boolean; // ok
expAliasSpread[1] as string; // ok: `[key: number]` is kept
expAliasSpread['a']; // error: prop-missing
