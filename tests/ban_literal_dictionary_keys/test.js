import type {
  ImportedLit,
  ImportedObj,
  ImportedOpaque,
  ImportedOpaqueStr,
  ImportedUnion,
} from './defs';

declare const sym: unique symbol;
declare const sym2: unique symbol;

// --- Direct single literals (all error) ---
type StrLit = {[key: 'a']: number}; // error
type NumLit = {[key: 1]: number}; // error
type TrueLit = {[key: true]: number}; // error
type FalseLit = {[key: false]: number}; // error
type BigIntLit = {[key: 1n]: number}; // error
type UniqueSymLit = {[key: typeof sym]: number}; // error

// --- Literal unions (all error) ---
type StrUnion = {[key: 'a' | 'b']: number}; // error
type NumUnion = {[key: 1 | 2]: number}; // error
type MixedLitUnion = {[key: 'a' | 1]: number}; // error
type BigIntUnion = {[key: 1n | 2n]: number}; // error
type UniqueSymUnion = {[key: typeof sym | typeof sym2]: number}; // error

// --- Unions with non-subsumed literals (all error) ---
type StrLitOrNum = {[key: 'a' | number]: number}; // error
type NumLitOrStr = {[key: 1 | string]: number}; // error
type StrLitOrNumLitOrStr = {[key: 'a' | 1 | string]: number}; // error
type NullableStrLit = {[key: ?'a']: number}; // error
type StrLitOrTemplate = {[key: 'a' | `foo_${string}`]: number}; // error
type StrLitOrBrandedStr = {[key: 'a' | (string & {__brand: 1})]: number}; // error
type InterTrueOrFalse = {[key: (true & {__brand: 1}) | false]: number}; // error
function checkMixedFunction(u: unknown) {
  if (typeof u === 'function') {
    type StrLitOrMixedFn = {[key: 'a' | typeof u]: number}; // error
  }
}

// --- Aliases, imports, type operators resolving to literals (all error) ---
type AliasLit = 'a';
type AliasUnion = 'a' | 'b';
type LocalObj = {a: 'x', b: 'y'};
type Id<T> = T;
type Cond<T> = T extends number ? 'a' | 'b' : string;
opaque type LocalOpaque = 'a';

type FromAliasLit = {[key: AliasLit]: number}; // error
type FromAliasUnion = {[key: AliasUnion]: number}; // error
type FromImportedLit = {[key: ImportedLit]: number}; // error
type FromImportedUnion = {[key: ImportedUnion]: number}; // error
type FromTypeApp = {[key: Id<'a'>]: number}; // error
type FromKeyof = {[key: keyof LocalObj]: number}; // error
type FromValues = {[key: Values<LocalObj>]: number}; // error
type FromIndexedAccess = {[key: LocalObj['a']]: number}; // error
type FromImportedIndexed = {[key: ImportedObj['a']]: number}; // error
type FromCond = {[key: Cond<1>]: number}; // error
type FromLocalOpaque = {[key: LocalOpaque]: number}; // error

// --- Template literals, string mappings, intersections containing literals (all error) ---
type TplNoHole = {[key: `foo`]: number}; // error
type TplLitHole = {[key: `foo_${'a' | 'b'}`]: number}; // error
type UpperLit = {[key: Uppercase<'a'>]: number}; // error
type InterLitAndSuper = {[key: 'a' & string]: number}; // error
type InterLitUnions = {[key: ('a' | 'b') & ('b' | 'c')]: number}; // error
type K = 'a';
type InterAlias = {[key: K & string]: number}; // error
type InterKeyof = {[key: keyof LocalObj & string]: number}; // error

// --- All declaration forms (all error) ---
type InexactObj = {[key: 'a']: number, ...}; // error

interface BadIface {
  [key: 'a' | 'b']: number; // error
}

declare interface BadDeclIface {
  [key: 1 | 2]: string; // error
}

declare class BadDeclClass {
  [key: 'a']: number; // error
  static [key: 1]: string; // error
}

// --- SynthesisMode / generic call & JSX child annotations (all error) ---
declare var React: any;
declare function id<T>(x: T): T;
id({} as {[key: 'a']: number}); // error

declare function mk<T>(): {x: T};
declare component Comp<T>(cb: (y: T) => void, children: T);
const el = <Comp cb={y => {}}>{mk<{[key: 'a']: number}>().x}</Comp>; // error

// --- Allowed non-literal dictionary keys (all ok) ---
type OkStr = {[key: string]: number}; // ok
type OkNum = {[key: number]: number}; // ok
type OkBool = {[key: boolean]: number}; // ok
type OkBigInt = {[key: bigint]: number}; // ok
type OkSym = {[key: symbol]: number}; // ok
type OkUnknown = {[key: unknown]: number}; // ok
type OkAny = {[key: any]: number}; // ok
type OkEmpty = {[key: empty]: number}; // ok
type OkNull = {[key: null]: number}; // ok
type OkVoid = {[key: void]: number}; // ok
type OkNullableStr = {[key: ?string]: number}; // ok
type OkPrimUnion = {[key: string | number | symbol]: number}; // ok
type OkTplStr = {[key: `foo_${string}`]: number}; // ok
type OkTplNum = {[key: `foo_${number}`]: number}; // ok
type OkUpperStr = {[key: Uppercase<string>]: number}; // ok
type OkCapTpl = {[key: Capitalize<`${string}abc`>]: number}; // ok
type OkCondStr = {[key: Cond<boolean>]: number}; // ok
type OkKeyofEmpty = {[key: keyof {}]: number}; // ok
type OkBrandedStr = {[key: string & {__brand: true}]: number}; // ok
type Loop = string & Loop;
type CyclicInter = {[key: Loop]: number}; // ok (terminates)

// Unions normalizing to general primitive / top types (all ok)
type OkSubsumedStr = {[key: 'a' | string]: number}; // ok
type OkSubsumedNum = {[key: 1 | number]: number}; // ok
type OkSubsumedBool = {[key: true | boolean]: number}; // ok
type OkBoolLitUnion = {[key: true | false]: number}; // ok (normalizes to boolean)
type OkSubsumedBigInt = {[key: 1n | bigint]: number}; // ok
type OkSubsumedSym = {[key: typeof sym | symbol]: number}; // ok
type OkSubsumedAny = {[key: 'a' | any]: number}; // ok
type OkSubsumedUnknown = {[key: 'a' | unknown]: number}; // ok
type OkSubsumedInterArm = {[key: ('a' | string) & string]: number}; // ok
type OkSubsumedInterOuter = {[key: ('a' & string) | string]: number}; // ok
type OkLitAndAny = {[key: 'a' & any]: number}; // ok
type OkInterAnyOuter = {[key: (string & any) | 'a']: number}; // ok

// Flow enums are nominal, not literal unions
enum E {
  A,
  B,
}
type OkEnum = {[key: E]: number}; // ok

// Generic type parameters are allowed
type OkGeneric<T> = {[key: T]: number}; // ok
type OkGenericBounded<T extends 'a'> = {[key: T]: number}; // ok
type OkGenericKeyof<T> = {[key: keyof T]: number}; // ok

// Imported opaque types stay opaque
type OkImportedOpaque = {[key: ImportedOpaque]: number}; // ok
type OkImportedOpaqueStr = {[key: ImportedOpaqueStr]: number}; // ok

// Mapped types (suggested replacement)
type OkMapped = {[K in 'a' | 'b']: number}; // ok
type OkMappedKeyof = {[K in keyof LocalObj]: number}; // ok

// Computed property keys are named properties, not index signatures
const valKey = 'k';
type OkComputedStr = {['a']: number}; // ok
type OkComputedNum = {[1]: number}; // ok
type OkComputedVal = {[valKey]: number}; // ok
type OkComputedSym = {[sym]: number}; // ok
interface OkComputedIface {
  ['a']: number; // ok
}
declare class OkComputedDeclClass {
  ['a']: number; // ok
}

// --- Contextual typing / hints must not be dropped ---
declare var arr: Array<{data: ?{[key: 'a']: string}}>; // error on key
function ctxReturn(): Array<{[key: 'a']: string}> { // error on key
  return arr.map(item => item.data ?? {}); // ok, no missing-local-annot
}

const ctxObj: {[key: 'a']: (x: number) => void} = { // error on key
  a: x => {
    x as number; // ok, x is contextually typed as number
  },
};
