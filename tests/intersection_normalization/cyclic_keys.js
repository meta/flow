type SelfKeyed = {[K in keyof SelfKeyed & string]: number};
declare const selfKeyed: SelfKeyed;
export const selfKeyedProp = selfKeyed.zz;

type MutualA = {[K in keyof MutualB & string]: number};
type MutualB = {[K in keyof MutualA & string]: number};
declare const mutualA: MutualA;
export const mutualKeyedProp = mutualA.zz;

type NestedSelfKeyed = {[K in (keyof NestedSelfKeyed & string) & 'a']: number};
declare const nestedSelfKeyed: NestedSelfKeyed;
export const nestedSelfKeyedProp = nestedSelfKeyed.zz;

type Grow<T> = Grow<[T]> & string;
declare const growing: Grow<number> & string;
export const growingExport = growing;
