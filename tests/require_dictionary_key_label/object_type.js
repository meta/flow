type Labeled = {[key: string]: number}; // ok
type Alias = string;
type AliasKey = {[Alias]: number}; // error
type ReadOnly = {readonly [Alias]: number}; // error
type Mixed = {foo: string, [Alias]: boolean}; // error
type Nested = {[key: string]: {[Alias]: string}}; // error on the inner key
type Generic<K extends string> = {[K]: number}; // error
type Mapped<O extends {...}> = {[K in keyof O]: O[K]}; // ok

// A computed key names one property, so it is not a dictionary.
type StringKey = {['a']: number}; // ok
type NumberKey = {[1]: number}; // ok
const k = 'k';
type ValueKey = {[k]: number}; // ok

let annot: {[Alias]: number} = {}; // error
function f(x: {[Alias]: number}): void {} // error
declare function g(x: {[Alias]: number}): void; // error

export type Exported = {[Alias]: number}; // error
