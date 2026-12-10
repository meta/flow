export type Elem = {tag: string};

export type SpreadLeft = {
  [index: number]: Elem,
  [name: string]: Elem | string,
};

export type SpreadRightOK = {
  [index: number]: Elem,
  [name: string]: string,
};

export type SpreadRightBadNum = {
  [index: number]: number,
  [name: string]: string,
};

export type StrSym = {
  [name: string]: string,
  [key: symbol]: number,
};

export type NumStrBool = {
  [index: number]: number,
  [name: string]: number | boolean,
};

export type IncompABBC = {
  [key: `a${string}` | `b${string}`]: {a: number, ...},
  [key: `b${string}` | `c${string}`]: {b: string, ...},
};
