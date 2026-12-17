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

declare const expAliasIface: Defs.ExportedAliasIface;
expAliasIface[1] as string; // ok: `[key: number]` is kept
expAliasIface['a']; // error: prop-missing
declare const expAliasMultiIface: Defs.ExportedAliasMultiIface;
expAliasMultiIface['a'] as string; // ok: [key: LocalLit] ignored, falls through to [key: string]
declare const expAliasGenericIface: Defs.ExportedAliasGenericIface<number>;
expAliasGenericIface['a'] as number; // ok: a polymorphic interface keeps its index signatures
declare const expAliasDeclClass: Defs.ExportedAliasDeclClass;
expAliasDeclClass.m(); // ok
expAliasDeclClass['a']; // error: prop-missing
declare const expAliasInlineIface: Defs.ExportedAliasInlineIface;
expAliasInlineIface['a']; // error: prop-missing
// Across modules, `keyof this` reads the index signature it keys through the signature evaluation
// of `keyof`, whose cycle makes it `any`, so the index signature is kept.
declare const expKeyofThis: Defs.ExportedKeyofThis;
expKeyofThis.k as string; // ok
expKeyofThis['x']; // ok
