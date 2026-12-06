// In TypeScript, a homomorphic mapped type gives back a primitive unchanged, distributes over a
// union, and maps arrays and tuples element-wise (`instantiateMappedType`). `Readonly`, `Partial`
// and `Required` are homomorphic mapped types.

type Mapped<T> = {[K in keyof T]: T[K]};
type ToNumber<T> = {[K in keyof T]: number};
type Renamed<T> = {[K in keyof T as `x${K & string}`]: T[K]};
declare const any_: any;

// A primitive, whatever the template, also with an `as` clause.
any_ as Readonly<string> as string; // OK
any_ as Partial<number> as number; // OK
any_ as Required<boolean> as boolean; // OK
any_ as Mapped<string> as string; // OK
any_ as ToNumber<string> as string; // OK
any_ as Renamed<string> as string; // OK
any_ as Readonly<bigint> as bigint; // OK
any_ as Readonly<symbol> as symbol; // OK

// `null` and `void`.
any_ as Readonly<null> as null; // OK
any_ as Readonly<void> as void; // OK
any_ as Partial<null> as null; // OK

// An enum type passes through; an enum object is not a primitive.
enum E {
  A,
  B,
}
any_ as Readonly<E> as E; // OK
any_ as Readonly<typeof E>; // ERROR: an enum object is not an object, array, or tuple

// Literals, template literals and string mappings.
any_ as Readonly<'a'> as 'a'; // OK
any_ as Partial<1> as 1; // OK
any_ as Readonly<`x${string}`> as `x${string}`; // OK
any_ as Readonly<Uppercase<string>> as string; // OK
'abc' as Readonly<Uppercase<string>>; // ERROR

// A type parameter bounded by a primitive stays a type parameter.
function generic<T extends string>(t: T, ro: Readonly<T>) {
  t as Readonly<T>; // OK
  ro as T; // OK
  ro.length as number; // OK
  'b' as Readonly<T>; // ERROR
  'b' as Partial<T>; // ERROR
}
function deferred<T extends string>(t: T): ToNumber<T> {
  return t; // ERROR: `T` may be a branded string, which is mapped as an object
}

// Arrays and tuples are mapped element-wise.
any_ as Readonly<Array<number>> as ReadonlyArray<number>; // OK
any_ as Readonly<Array<number>> as Array<number>; // ERROR
any_ as Partial<[number, string]> as [a?: number, b?: string]; // OK
any_ as Partial<Array<number>> as Array<number | undefined>; // OK
any_ as Partial<Array<number>> as Array<number>; // ERROR
any_ as Partial<ReadonlyArray<number>> as ReadonlyArray<number | undefined>; // OK
any_ as Required<Array<number | undefined>> as Array<number>; // OK

// Unions distribute.
any_ as Readonly<string | {a: number}> as string | {readonly a: number}; // OK
any_ as Partial<{a: number} | null> as {a?: number} | null; // OK
type Obj = {k: 1, j: 2};
any_ as Readonly<keyof Obj> as 'k' | 'j'; // OK
function bound<T extends Values<{s?: ?{a: number}}>>(x: Partial<T>): null | void {
  return x; // ERROR: may be `{a?: number}`
}

// An intersection is not a primitive: it is mapped as an object.
any_ as Readonly<string & {_b: 1}>; // ERROR

// `Pick` is not homomorphic in this sense.
any_ as Pick<string, 'length'> as string; // ERROR
