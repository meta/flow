/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

type A = {a: 1};

// As in TypeScript, an upper index signature is related to the lower ones that apply to its key,
// or, for an object type, to each lower one whose key applies to its key; keys are not related.
declare const narrowKeys: {[k: `a${string}`]: number, [k: number]: number};
narrowKeys satisfies {[k: string]: number}; // OK
declare const narrowWrongValue: {[k: `a${string}`]: number, [k: number]: string};
narrowWrongValue satisfies {[k: string]: number}; // ERROR: string ~> number
declare const stringKeyed: {[k: string]: A};
stringKeyed satisfies {[k: `a${string}`]: A}; // OK
stringKeyed satisfies {readonly [k: `a${string}`]: A}; // OK
stringKeyed satisfies {[k: number]: A}; // OK
declare const numberKeyed: {[k: number]: A};
numberKeyed satisfies {[k: string]: A}; // OK
declare const symbolKeyed: {[k: symbol]: A};
symbolKeyed satisfies {[k: string]: A}; // OK: nothing applies to `string`

// A generic key is a mapped type over the key, whose keys the lower keys must be
function toGeneric<K extends string>(o: {[k: string]: number}): Record<K, number> {
  return o; // ERROR: `string` is not `K`
}
function sameGeneric<K extends string>(o: Record<K, number>): Record<K, number> {
  return o; // OK
}

// Each member of a union key is related on its own
interface UnionKeyed {
  [k: string | symbol]: number;
}
interface MixedValues {
  [k: string]: number;
  [k: symbol]: string;
}
declare const mixedValues: MixedValues;
mixedValues satisfies UnionKeyed; // ERROR: string ~> number

// An `any` value beside a `string` key always holds
interface AnyDict {
  [k: string]: any;
}
interface NarrowIface {
  [k: `a${string}`]: number;
}
declare const narrowIface: NarrowIface;
narrowIface satisfies AnyDict; // OK

// An interface or an object type with call signatures has no inferred index signatures
interface StringKeyed {
  [k: string]: number;
}
narrowIface satisfies StringKeyed; // ERROR: no index signature applies to `string`
declare const callable: {(): void, [k: `a${string}`]: number};
callable satisfies {[k: string]: number}; // ERROR: no index signature applies to `string`
interface NumericStringKeyed {
  [k: `${number}`]: number;
}
interface NumberKeyed {
  [k: number]: number;
}
declare const numericStringKeyed: NumericStringKeyed;
numericStringKeyed satisfies NumberKeyed; // ERROR: `number` does not apply to `${number}`

// Keys built from type parameters, and keys and values written through aliases
function toTemplateGeneric<K extends string>(o: {[k: string]: number}): Record<`a${K}`, number> {
  return o; // ERROR: `string` is not `a${K}`
}
type AliasedKey = string | symbol;
interface AliasedUnionKeyed {
  [k: AliasedKey]: number;
}
mixedValues satisfies AliasedUnionKeyed; // ERROR: string ~> number
type AliasedAny = any;
interface AliasedAnyDict {
  [k: string]: AliasedAny | null;
}
narrowIface satisfies AliasedAnyDict; // OK: a union with `any` is `any`
