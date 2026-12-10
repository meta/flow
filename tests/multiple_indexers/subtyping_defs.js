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
  readonly [key: boolean | symbol]: {a: number, ...},
  readonly [key: symbol | bigint]: {b: string, ...},
};

export type OverlapIncompTargetOK = {
  readonly [key: boolean]: {a: number, ...},
  readonly [key: symbol]: {a: number, b: string, ...},
  readonly [key: bigint]: {b: string, ...},
};

export type OverlapIncompTargetBad = {
  readonly [key: boolean]: {a: number, ...},
  readonly [key: symbol]: {a: number, b: number, ...},
  readonly [key: bigint]: {b: string, ...},
};

export type PartialL = {
  [k: boolean | symbol]: boolean,
  [k: symbol | bigint]: string | boolean,
};

export type PartialU = {
  [k: boolean]: boolean,
  [k: symbol | bigint]: string | boolean,
};

export type PartialCovL = {
  readonly [k: boolean]: string,
  readonly [k: symbol | bigint]: number,
};

export type UnionCovOK = {
  readonly [k: boolean]: number,
  readonly [k: symbol]: number,
};

export type UnionCovBad = {
  readonly [k: boolean]: number,
  readonly [k: symbol]: string,
};

export type FlowCovSubBad = {
  readonly [k: `a${string}`]: number,
  readonly [index: number]: string,
};

export type ReadOnlyAB = {
  readonly [k: number]: number,
  readonly [k: `b${string}`]: boolean,
};

export type WriteOnlyNumSym = {
  writeonly [index: number]: number,
  writeonly [k: symbol]: boolean,
};

export type MultiWithNumAndGenericKey<K, V> = {
  [index: number]: number,
  [key: K]: V,
};
