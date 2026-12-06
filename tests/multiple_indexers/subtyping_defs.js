export type Base = {a: number, ...};
export type Sub = {a: number, b: string, ...};

export type AnyUnknownNum = {
  [k: any]: unknown,
  [index: number]: number,
};

export type StrUnknownNum = {
  [k: string]: unknown,
  [index: number]: number,
};

export type AnyMixedStrMixedRO = {
  readonly [k: any]: unknown,
  readonly [k: string]: unknown,
};

export type NumStr = {
  [index: number]: number,
  [name: string]: string,
};

export type StrNum = {
  [name: string]: string,
  [index: number]: number,
};

export type NumStrRO = {
  readonly [index: number]: number,
  readonly [name: string]: string,
};

export type BothSubBase = {
  [index: number]: Sub,
  [name: string]: Base,
};

export type BothSubBaseRO = {
  readonly [index: number]: Sub,
  readonly [name: string]: Base,
};

export type BoolNumStr = {
  [index: number]: boolean,
  [name: string]: string,
};

export type OverlapIncompRO = {
  readonly [key: 'a' | 'b']: {a: number, ...},
  readonly [key: 'b' | 'c']: {b: string, ...},
};

export type OverlapIncompTargetOK = {
  readonly [key: 'a']: {a: number, ...},
  readonly [key: 'b']: {a: number, b: string, ...},
  readonly [key: 'c']: {b: string, ...},
};

export type OverlapIncompTargetBad = {
  readonly [key: 'a']: {a: number, ...},
  readonly [key: 'b']: {a: number, b: number, ...},
  readonly [key: 'c']: {b: string, ...},
};

export type PartialL = {
  [k: 'a' | 'b']: boolean,
  [k: 'b' | 'c']: string | boolean,
};

export type PartialU = {
  [k: 'a']: boolean,
  [k: 'b' | 'c']: string | boolean,
};

export type PartialCovL = {
  readonly [k: 'a']: string,
  readonly [k: 'b' | 'c']: number,
};

export type UnionCovOK = {
  readonly [k: 'a']: number,
  readonly [k: 'b']: number,
};

export type UnionCovBad = {
  readonly [k: 'a']: number,
  readonly [k: 'b']: string,
};

export type FlowCovSubBad = {
  readonly [k: 'a']: number,
  readonly [index: number]: string,
};

export type ReadOnlyAB = {
  readonly [k: 'a']: number,
  readonly [k: 'b']: boolean,
};

export type WriteOnlyNumSym = {
  writeonly [index: number]: number,
  writeonly [k: symbol]: boolean,
};

export type MultiWithNumAndGenericKey<K, V> = {
  [index: number]: number,
  [key: K]: V,
};
