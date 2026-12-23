declare function named(x: string, ...rest: Array<number>): void;
type Named = (x: number) => void;
type InUnion = string | (() => void);
type Indexer = {[key: string]: number};
declare const sym: unique symbol;
const strKey = 'k';
type ComputedKeys = {['a']: number, [1]: boolean, [sym]: string, [strKey]: number};
type Mapped<O extends {...}> = {[K in keyof O]: O[K]};
type Members = {
  a: string
  b: number
};
declare class C {
  a: string
  b: number;
}
const f = (cb: (x: string) => void): void => {};
const cast = 1 as number;
type Exact = {a: string};
type Bounded<T extends string> = T;
interface Iter {
  [Symbol.iterator](): Iterator<string>;
}
type Callable = {(): void};
declare function isString(x: unknown): x is string;

libNamed('');
