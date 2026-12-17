// Exported index signatures whose keys resolve to literals are ignored across module boundaries too.
type LocalStr = string;
type LocalLit = 'a';
type LocalUnion = 'a' | 'b';
type LocalLitOrNum = 'a' | number;
type LocalKeyed = {a: 'x', b: 'y'};
export type ExportedAliasKey = {[key: LocalUnion]: number}; // error
export type ExportedAliasMulti = {[key: LocalLit]: number, [key: string]: string}; // error
export type ExportedAliasLitOrNum = {[key: LocalLitOrNum]: string}; // error
export type ExportedKeyofKey = {[key: keyof LocalKeyed]: number}; // error
export type ExportedAliasGeneric<V> = {[key: LocalLit]: V}; // error
export type ExportedStrKey = {[key: LocalStr]: number}; // ok

// Keys behind destructors are decided across module boundaries, as they are locally.
type LocalLitSource = {a: 'lit'};
export type ExportedIndexedKey = LocalLitSource['a'] | number;
export type ExportedIndexedKeyed = {[key: LocalLitSource['a'] | number]: number}; // error

// A key reading a value annotated with the type it keys needs that type while it is resolved, a
// cycle (TypeScript reports `q` as missing at the same place, TS2339).
declare export const selfTypedValue: ExportedSelfTyped;
export type ExportedSelfTyped = {[key: typeof selfTypedValue.q]: number, q: string}; // error: recursive-definition

export type ExportedAliasSpread = {...{foo: boolean}, [key: LocalLitOrNum]: string}; // error

export interface ExportedAliasIface {
  [key: LocalLitOrNum]: string; // error
}

export interface ExportedAliasMultiIface {
  [key: LocalLit]: number; // error
  [key: string]: string;
}

export interface ExportedAliasGenericIface<V> {
  [key: LocalLit]: V; // error
}

export declare class ExportedAliasDeclClass {
  [key: LocalLit]: number; // error
  m(): void;
}

export type ExportedAliasInlineIface = interface {[key: LocalLit]: number}; // error

export interface ExportedKeyofThis {
  k: string;
  [key: keyof this]: number;
}
