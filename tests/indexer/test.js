type Key1 = StringPrefix<'foo'> | StringPrefix<'bar'>; // make an indexer key type with constrained key set
var o1: {[key: Key1]: number} = {
  foo: 0,
  bar: "", // error: string ~/~ number
};
o1.foo; // OK
o1.qux; // error: qux not found
o1.toString(); // ok

type R = {foo: any, bar: any};
type Key2 = keyof R; // mapped type from keyof
var o2: {[K in Key2]?: number} = { foo: 0 }; // OK to leave out bar
o2.bar; // OK to access bar
o2.qux; // error: qux not found

class C<X> {
  x: {[key: keyof X]: any}; // object with larger key set than X's
}
class D extends C<{foo: number, bar: string, ...}> {
  x: { foo: number, qux: boolean, ... }; // error: qux not found
}

type AnyKey = keyof any;
var o3: {[key: AnyKey]: number} = { foo: 0 };
