export const dict: {[key: string]: number} = {};
export type DictKey = keyof typeof dict;

export type NestedKeyA = 'a';
export type NestedKeyB = NestedKeyA | 'b' | 'c';
export type NestedKeyOuter = NestedKeyB | 'd' | 'e';
type NestedDict<K extends string> = Readonly<{[key: K]: number}>;
declare export const nestedDict: NestedDict<NestedKeyOuter>;
