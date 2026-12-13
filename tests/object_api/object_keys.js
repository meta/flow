var sealed = {one: 'one', two: 'two'};
Object.keys(sealed) as Array<'one'|'two'>;
Object.keys(sealed) as void; // error, Array<string>

var dict: { [k: number]: string } = {};
Object.keys(dict).forEach(k => {
  k as number // error: string ~> number
});

{
  // Union dict
  declare const x: {[key: string | number]: unknown}
  Object.keys(x) as Array<string>; // OK
}

var any: any = {};
Object.keys(any) as Array<number>; // no error, Array<any>

class Foo {
  prop: string;
  foo() {}
}
// constructor and foo not enumerable
Object.keys(new Foo()) as Array<'error'>; // error: prop ~> error

class Bar extends Foo {
  bar_prop: string;
  bar() {}
}
// only own enumerable props
Object.keys(new Bar()) as Array<'error'>; // error: bar_prop ~> error

var tests = [
  // dictionary of prefix strings -> array of prefix strings
  function(dict: {[key: StringPrefix<'hi_'>]: unknown}) {
    Object.keys(dict) as Array<StringPrefix<'hi_'>>;
    Object.keys(dict) as Array<'bye'>; // error
  },

  // dictionary of numbers -> array of generic strings
  function(dict: {[key: number]: unknown}) {
    Object.keys(dict) as Array<string>;
    Object.keys(dict) as Array<'123'>; // error: wider than '123'
  },

  // a literal computed key is a named property, so its own name comes back
  function(obj: {['hi']: unknown}) {
    Object.keys(obj) as Array<'hi'>; // OK
    Object.keys(obj) as Array<'bye'>; // ERROR
  },

  // a number literal computed key comes back as that key spelled as a string
  function(obj: {[123]: unknown}) {
    Object.keys(obj) as Array<'123'>; // OK
    Object.keys(obj) as Array<'456'>; // ERROR
  },
];

// Interfaces
declare const iface: interface {a: number, b: string};
declare const ifaceDict: interface {[key: StringPrefix<'x_'> | StringPrefix<'y_'>]: boolean};
declare const ifaceBoth: interface {[key: StringPrefix<'x_'> | StringPrefix<'y_'>]: boolean, z: number};

Object.keys(iface) as Array<'a' | 'b'>; // OK
Object.keys(ifaceDict) as Array<StringPrefix<'x_'> | StringPrefix<'y_'>>; // OK
Object.keys(ifaceBoth) as Array<StringPrefix<'x_'> | StringPrefix<'y_'> | 'z'>; // OK
Object.keys(ifaceDict) as Array<'$value' | '$key'>; // ERROR

// Invalid values
Object.keys(undefined); // ERROR
Object.keys(null); // ERROR
Object.keys(1); // ERROR
Object.keys(true); // ERROR

// Opaque types
declare opaque type OpaqueKey;
{
  declare const opaqueDict: {[key: OpaqueKey]: number};
  Object.keys(opaqueDict)[0] as OpaqueKey; // OK: the key stays opaque, as a generic key does
}

declare opaque type OpaqueKeyWithSupertype1: string;
{
  declare const opaqueDict: {[key: OpaqueKeyWithSupertype1]: number};
  Object.keys(opaqueDict)[0] as OpaqueKeyWithSupertype1; // OK
  Object.keys(opaqueDict)[0] as empty; // ERROR
}

type A<T> = T;
declare opaque type OpaqueKeyWithSupertype2: A<string>;
{
  declare const opaqueDict: {[key: OpaqueKeyWithSupertype2]: number};
  Object.keys(opaqueDict)[0] as OpaqueKeyWithSupertype2; // OK
}

declare opaque type OpaqueKeyWithSupertype3: string | boolean;
{
  declare const opaqueDict: {[key: OpaqueKeyWithSupertype3]: number};
  Object.keys(opaqueDict)[0] as OpaqueKeyWithSupertype3; // OK: the key stays opaque, as a generic key does
}

declare opaque type OpaqueKeyWithSupertype4: string | A<string>;
{
  declare const opaqueDict: {[key: OpaqueKeyWithSupertype4]: number};
  Object.keys(opaqueDict)[0] as OpaqueKeyWithSupertype4; // OK
}

opaque type OpaqueKeyWithSupertypeAndLocal: StringPrefix<'a_'> | StringPrefix<'b_'> = StringPrefix<'a_'>;
{
  declare const opaqueDict: {[key: OpaqueKeyWithSupertypeAndLocal]: number};
  const x = Object.keys(opaqueDict)[0];
  x as StringPrefix<'a_'>; // OK
}

// Unions
declare const objects: {a: number} | {b: string};
Object.keys(objects) as Array<'a' | 'b'>; // OK
declare const literals: 'a' | 'b';
Object.keys(literals); // ERROR, once for the union
