export type InterA = {
  [index: number]: {a: number, ...},
  [name: string]: {b: string, ...},
};

export type InterB = {
  [index: number]: {c: boolean, ...},
  [name: string]: {d: number, ...},
};

export type PartialL = {
  [key: string | symbol | boolean]: {a: number, ...},
  [key: boolean | symbol]: {x: boolean, ...},
};

export type PartialR = {
  [key: symbol | `c${string}`]: {b: string, ...},
};

export type OverlapSelf = {
  [key: number | symbol]: number,
  [key: symbol | `c${string}`]: string,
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
