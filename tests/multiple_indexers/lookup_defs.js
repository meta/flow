export type MultiNumStr = {
  named: boolean,
  [index: number]: number,
  [name: string]: string,
};

export type MultiIncomparable = {
  [key: `a${string}` | `b${string}`]: {a: number, ...},
  [key: `b${string}` | `c${string}`]: {b: string, ...},
};

export type MultiNumSym = {
  [index: number]: number,
  [key: symbol]: string,
};

export type MultiMixedPolarity = {
  readonly [key: `a${string}` | `b${string}`]: {a: number, ...},
  [key: `b${string}` | `c${string}`]: {b: string, ...},
};

export type MultiWriteOnlyAndNeutral = {
  writeonly [key: `a${string}` | `b${string}`]: {a: number, ...},
  [key: `b${string}` | `c${string}`]: {b: string, ...},
};

export type MultiWriteOnlyAndReadOnly = {
  writeonly [index: number]: string,
  readonly [name: string]: boolean,
};

export type MultiWriteOnlyAndNeutralNumStr = {
  writeonly [index: number]: string,
  [name: string]: boolean,
};

export type MultiWithGenericKey<K> = {
  [name: string]: number,
  [key: K]: string,
};

export type MultiWithNumGenericKey<K extends number> = {
  [name: string]: number,
  [key: K]: string,
};

declare export opaque type OpaqueKey1;
declare export opaque type OpaqueKey2;

export type MultiOpaqueKeys = {
  readonly [key: OpaqueKey1]: number,
  [key: OpaqueKey2]: string,
};

export type MultiExhaustiveSpecific = {
  [index: number]: 'num',
  [name: string]: 'str',
};

export type MultiExhaustiveIncomparable = {
  [key: `a${string}` | `b${string}`]: {a: 'x', ...},
  [key: `b${string}` | `c${string}`]: {b: 'y', ...},
};

export type MultiExhaustiveMixedReadable = {
  writeonly [key: `a${string}` | `b${string}`]: 'writeonly',
  readonly [key: `b${string}` | `c${string}`]: 'readable',
};

export type MultiExhaustiveWriteOnly = {
  writeonly [index: number]: 'num',
  readonly [name: string]: 'str',
};

export type MultiExhaustiveDisjoint = {
  [index: number]: 'num',
  [key: symbol]: 'sym',
};

export interface BaseWithUnresolvedMultiIndexer<T> {
  [index: number]: number;
  [key: T]: boolean;
}

export interface DerivedWithStringIndexer<T>
  extends BaseWithUnresolvedMultiIndexer<T> {
  [name: string]: string;
}
