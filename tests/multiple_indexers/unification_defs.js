export type NumStr = {
  [index: number]: number,
  [name: string]: string,
};

export type StrNum = {
  [name: string]: string,
  [index: number]: number,
};

export type BoolStr = {
  [index: number]: boolean,
  [name: string]: string,
};

export type AnyNum = {
  [k: any]: unknown,
  [index: number]: number,
};

export type StrUnknownNum = {
  [k: string]: unknown,
  [index: number]: number,
};

export type IncompABBC = {
  [key: `a${string}` | `b${string}`]: {a: number, ...},
  [key: `b${string}` | `c${string}`]: {b: string, ...},
};

export type NumStrWithNamed = {
  '0': number,
  foo: string,
  [index: number]: number,
  [name: string]: string,
};

export type NumStrWithBadNamed = {
  '0': string,
  foo: string,
  [index: number]: number,
  [name: string]: string,
};

export type SharedTvarDict<T, U> = {
  [k: string]: T,
  [k: T]: number,
  [k: U]: number,
};

export type ConcreteSharedDict = {
  [k: string]: number,
  [k: symbol]: number,
  [k: number]: number,
};

export type AnyBoolGenericStr<K> = {
  [k: any]: boolean | string,
  [k: K]: string,
};

export type SymStrStrBool = {
  [k: symbol]: string,
  [k: string]: boolean | string,
};

export type StrOrNumThenStr = {
  [k: string | number]: string,
  [k: string]: string,
};

export type StrThenStrOrNum = {
  [k: string]: string,
  [k: string | number]: string,
};

export type DupPair<K> = {
  [k: K]: number,
  [k: string]: number,
};
