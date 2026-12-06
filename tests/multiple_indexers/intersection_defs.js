export type InterA = {
  [index: number]: {a: number, ...},
  [name: string]: {b: string, ...},
};

export type InterB = {
  [index: number]: {c: boolean, ...},
  [name: string]: {d: number, ...},
};

export type PartialL = {
  [key: string]: {a: number, ...},
  [key: 'a' | 'b']: {x: boolean, ...},
};

export type PartialR = {
  [key: 'b' | 'c']: {b: string, ...},
};

export type OverlapSelf = {
  [key: 'a' | 'b']: number,
  [key: 'b' | 'c']: string,
};

export interface SibA {
  [index: number]: {a: number, ...};
  [name: string]: {a: number, ...};
}

export interface SibB {
  [name: string]: {b: string, ...};
}

export interface SibAB extends SibA, SibB {}
export interface SibBA extends SibB, SibA {}

export type ReactConfigMulti = {
  ref?: empty,
  [name: string]: string,
  [key: symbol]: boolean,
};

export type ReactDefaultsMulti = {
  ref?: empty,
  [index: number]: number,
  [name: string]: string,
};

export type ReactExpectedOK = {
  readonly [index: number]: number | string,
  readonly [name: string]: string,
  readonly [key: symbol]: boolean,
};

export type ReactExpectedBad = {
  readonly [name: string]: string,
  readonly [key: symbol]: boolean,
};
