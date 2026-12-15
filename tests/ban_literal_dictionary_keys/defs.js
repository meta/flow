export type ImportedLit = 'a';
export type ImportedUnion = 'a' | 'b';
export type ImportedObj = {a: 'x', b: 'y'};
export opaque type ImportedOpaque = 'a';
export opaque type ImportedOpaqueStr: string = string;

// Exported literal-keyed indexers must also be ignored across module boundaries (`type_sig_merge`).
export type ExportedBadExact = {[key: 'a']: number}; // error
export type ExportedBadInexact = {[key: 'a']: number, ...}; // error
export type ExportedBadMulti = {[key: 'a']: number, [key: string]: string}; // error
export type ExportedBadSpread = {...{foo: boolean}, [key: 'a']: number}; // error
export type ExportedBadTpl = {[key: `foo_${'a' | 'b'}`]: number}; // error
export type ExportedBadUpper = {[key: Uppercase<'a'>]: number}; // error
export type ExportedBadInter = {[key: 'a' & string]: number}; // error
export type ExportedStrLitOrNum = {[key: 'a' | number]: string}; // error

export interface ExportedBadIface {
  [key: 'a' | 'b']: number; // error
}

export interface ExportedMultiIface {
  [key: 'a']: number; // error
  [key: string]: string;
}

export declare class ExportedBadClass {
  [key: 'a']: number; // error
}

export declare class ExportedMultiClass {
  [key: 'a']: number; // error
  [key: string]: string;
}

// Exported `this`-referencing indexer keys must not panic in `type_sig_merge`
export interface ExportedSelfKeyof {
  k: string;
  [key: keyof this]: number; // error: keyof this is 'k'
}

export declare class ExportedSelfField {
  k: string;
  f: {[key: this['k']]: number}; // ok: this['k'] is string
}
