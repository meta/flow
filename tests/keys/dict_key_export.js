export const dict: {[key: string]: number} = {};
export type DictKey = keyof typeof dict;

export type NestedKeyA = 'a';
export type NestedKeyB = NestedKeyA | 'b' | 'c';
export type NestedKeyOuter = NestedKeyB | 'd' | 'e';
type NestedDict<K extends string> = Readonly<{[key: K]: number}>;
declare export const nestedDict: NestedDict<NestedKeyOuter>;

// Cross-file annotation inference (`AnnotGetKeysT`) on void/null/unknown must produce `empty`, not `any`.
declare const mapVoidKey: {[K in keyof void | 'x']: number};
export const spreadVoidKey = {...mapVoidKey, y: 2};
declare const objForKey: {a: string};
declare const kVoid: keyof void;
export const propOfVoidKey = objForKey[kVoid];

declare const mapUnionVoidKey: {[K in keyof (void | {a: number}) | 'x']: number};
export const spreadUnionVoidKey = {...mapUnionVoidKey, y: 2};
declare const kUnionVoid: keyof (void | {a: number});
export const propOfUnionVoid = objForKey[kUnionVoid];
