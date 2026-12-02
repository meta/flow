// @flow
type Foo = string;
function f(Foo: number, x: Foo) {} // error: Flow resolves a type name to a value

// A heritage clause reads a value, here the class rather than the type parameter.
declare class HBase {
  b: string;
}
function hf<HBase>(): void {
  declare class HD extends HBase {}
  new HD().b as number; // error
}

// The same in a Flow file.
type FSelf = string;
declare const FSelf: typeof FSelf; // error: recursive definition
