import type {
  ExportedBadClass,
  ExportedBadExact,
  ExportedBadIface,
  ExportedBadInexact,
  ExportedBadInter,
  ExportedBadMulti,
  ExportedBadSpread,
  ExportedBadTpl,
  ExportedBadUpper,
  ExportedMultiClass,
  ExportedMultiIface,
  ExportedSelfField,
  ExportedSelfKeyof,
  ExportedStrLitOrNum,
  ImportedLit,
  ImportedObj,
  ImportedOpaque,
  ImportedOpaqueStr,
  ImportedUnion,
} from './defs';
import type {CycleCfg} from './cycle_a';
import type {ModBanned} from 'lib_mod';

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
// As in TypeScript, the members of the key that are not literals keep their index signatures
{
  declare const strLitOrNum: StrLitOrNum;
  strLitOrNum[1] as number; // ok: `[key: number]` is kept
  strLitOrNum['a']; // error: prop-missing
  declare const numLitOrStr: NumLitOrStr;
  numLitOrStr['x'] as number; // ok: `[key: string]` is kept
  interface StrLitOrNumIface {
    [key: 'a' | number]: number; // error
  }
  declare const strLitOrNumIface: StrLitOrNumIface;
  strLitOrNumIface[1] as number; // ok: `[key: number]` is kept
  // `null`, `void`, booleans and bigints are not keys, so nothing is kept
  declare const strLitOrNull: {[key: 'a' | null]: number}; // error
  strLitOrNull[null]; // error: invalid-computed-prop
  declare const strLitOrBoolOrNum: {[key: 'a' | boolean | number]: number}; // error
  strLitOrBoolOrNum[1] as number; // ok: `[key: number]` is kept
  strLitOrBoolOrNum[true]; // error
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
type TplAliasHole = {[key: `foo_${AliasUnion}`]: number}; // error
type UpperLit = {[key: Uppercase<'a'>]: number}; // error
type UpperAlias = {[key: Uppercase<AliasLit>]: number}; // error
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

// Generic type parameters are classified by their bounds
type OkGeneric<T> = {[key: T]: number}; // ok
type OkGenericStrBounded<T extends string> = {[key: T]: number}; // ok
type BadGenericBounded<T extends 'a'> = {[key: T]: number}; // error
type BadGenericUnionBounded<T extends 'a' | 'b'> = {[key: T]: number}; // error
type BadGenericTplBounded<T extends 'a'> = {[key: `foo_${T}`]: number}; // error
type BadGenericAliasBounded<T extends AliasUnion> = {[key: T]: number}; // error
type OkGenericKeyof<T> = {[key: keyof T]: number}; // ok
{
  declare const genBounded: BadGenericBounded<'a'>;
  genBounded['a']; // error: prop-missing (ignored indexer)
  declare const genStrBounded: OkGenericStrBounded<string>;
  genStrBounded['a'] as number; // ok
}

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

// --- Contextual typing / hints on surrounding containers are preserved, while ignored indexers do not contextually type ---
declare var arr: Array<{data: ?{[key: 'a']: string}}>; // error on key
function ctxReturn(): Array<{[key: 'a']: string}> { // error on key
  return arr.map(item => item.data ?? {}); // ok, no missing-local-annot
}

const ctxObj: {[key: 'a']: (x: number) => void} = { // error on key + extra prop on `{}`
  a: x => { // error: missing-local-annot (ignored indexer provides no contextual type)
    x as number;
  },
};

// --- Ignored dictionary indexers behave as omitted (matching TS) ---
{
  declare const strLit: StrLit;
  strLit['a']; // error: prop-missing (ignored indexer)
  strLit as {}; // ok: exact empty object
  ({a: 1}) as StrLit; // error: extra property on exact `{}`
  const badKey: keyof StrLit = 'a'; // error: keyof StrLit is empty
  const badVal: Values<StrLit> = 1; // error: Values<StrLit> is empty
  void badKey;
  void badVal;

  declare const inexact: InexactObj;
  inexact['a']; // error: prop-missing (ignored indexer)
  ({a: 1}) as InexactObj; // ok: inexactness preserved (`{...}`)

  type WithProp = {foo: boolean, [key: 'a']: number}; // error on key
  declare const withProp: WithProp;
  withProp.foo as boolean; // ok
  withProp['a']; // error: prop-missing

  type MultiObj = {[key: 'a']: number, [key: string]: string}; // error on 'a'
  declare const multiObj: MultiObj;
  multiObj['a'] as string; // ok: [key: 'a'] ignored, falls through to [key: string]
  multiObj['a'] as number; // error: string ~> number

  type SpreadWithBad = {...{foo: boolean}, [key: 'a']: number}; // error on key
  declare const spreadObj: SpreadWithBad;
  spreadObj.foo as boolean; // ok
  spreadObj['a']; // error: prop-missing

  type GenericWithBad<T> = {x: T, [key: 'a']: T}; // error on key
  declare const genBad: GenericWithBad<boolean>;
  genBad.x as boolean; // ok: type parameter substitution preserved
  genBad['a']; // error: prop-missing

  declare const badIface: BadIface;
  badIface['a']; // error: prop-missing

  interface MultiIface {
    [key: 'a']: number; // error on 'a'
    [key: string]: string;
  }
  declare const multiIface: MultiIface;
  multiIface['a'] as string; // ok: [key: 'a'] ignored, falls through to [key: string]
  multiIface['a'] as number; // error: string ~> number

  declare const badDeclClass: BadDeclClass;
  badDeclClass['a']; // error: prop-missing
}

// --- Edge cases: `this`-referencing keys, complex templates/mappings, intersections, `empty` ---
{
  // `this`-referencing keys in declare class must not panic
  declare class SelfKeyofDecl {
    k: string;
    [key: keyof this]: number; // error: keyof this is 'k'
  }
  declare class SelfIndexedDecl {
    k: string;
    [key: this['k']]: number; // ok: this['k'] is string
  }

  // Complex template literals & string mappings with literal aliases (all error & ignored)
  type InnerTpl = `bar_${AliasLit}`;
  type NumKeyObj = {1: number};
  type EmptyStr = '';
  type UpperTplAlias = {[key: Uppercase<`foo_${AliasLit}`>]: number}; // error
  type TplUpperAlias = {[key: `foo_${Uppercase<AliasLit>}`]: number}; // error
  type NestedTplAlias = {[key: `foo_${InnerTpl}`]: number}; // error
  type TplInterAlias = {[key: `foo_${'a' & string}`]: number}; // error
  type UpperNumKey = {[key: Uppercase<keyof NumKeyObj>]: number}; // error
  type TplNumKey = {[key: `foo_${keyof NumKeyObj}`]: number}; // error
  type TplLitOrNum = {[key: `foo_${'a' | number}`]: number}; // error
  type CapEmptyTpl = {[key: Capitalize<`${EmptyStr}abc`>]: number}; // error
  declare const tplLitOrNum: TplLitOrNum;
  tplLitOrNum['foo_a']; // error: prop-missing

  // Subsumed or pattern template literals remain allowed
  type OkTplSubsumed = {[key: `foo_${'a' | string}`]: number}; // ok
  type OkTplMixedPattern = {[key: `foo_${'a'}_${string}`]: number}; // ok
  declare const okTplSub: OkTplSubsumed;
  okTplSub['foo_a'] as number; // ok

  // Intersections that eliminate literals or reduce to non-literal primitives stay valid
  type OkInterNum = {[key: ('a' | number) & number]: number}; // ok
  type OkInterStr = {[key: (1 | string) & string]: number}; // ok
  type OkInterDisjointStr = {[key: 'a' & 'b']: number}; // ok
  type OkInterDisjointPrim = {[key: 'a' & number]: number}; // ok
  type OkInterUnknown = {[key: 'a' | (string & unknown)]: number}; // ok
  type OkInterSelf = {[key: 'a' | (string & string)]: number}; // ok
  declare const okInterNum: OkInterNum;
  okInterNum[0] as number; // ok (indexer NOT dropped)
  declare const okInterStr: OkInterStr;
  okInterStr['x'] as number; // ok (indexer NOT dropped)
  declare const okInterUnknown: OkInterUnknown;
  okInterUnknown['a'] as number; // ok (indexer NOT dropped)

  // `empty` / `keyof {}` alongside literal still reports error (and direct `empty` is ignored)
  type EmptyAlias = empty;
  type BadEmptyTplOrLit = {[key: `foo_${keyof {}}` | 'a']: number}; // error
  type BadEmptyInterOrLit = {[key: 'a' | (empty & 'b')]: number}; // error
  type BadEmptyUpperOrLit = {[key: 'a' | Uppercase<EmptyAlias>]: number}; // error
  type BadDirectEmptyOrLit = {[key: 'a' | empty]: number}; // error
  declare const badDirectEmpty: BadDirectEmptyOrLit;
  badDirectEmpty['a']; // error: prop-missing
}

// --- Cross-module (`type_sig_merge`) and libdef ignored indexers ---
{
  declare const expExact: ExportedBadExact;
  expExact['a']; // error: prop-missing
  expExact as {}; // ok: exactness preserved across export
  ({a: 1}) as ExportedBadExact; // error: extra property on exact `{}`

  declare const expInexact: ExportedBadInexact;
  expInexact['a']; // error: prop-missing
  ({a: 1}) as ExportedBadInexact; // ok: inexactness preserved across export

  declare const expMulti: ExportedBadMulti;
  expMulti['a'] as string; // ok: [key: 'a'] ignored, falls through to [key: string]
  expMulti['a'] as number; // error: string ~> number

  declare const expSpread: ExportedBadSpread;
  expSpread.foo as boolean; // ok
  expSpread['a']; // error: prop-missing

  declare const expTpl: ExportedBadTpl;
  expTpl['foo_a']; // error: prop-missing

  declare const expUpper: ExportedBadUpper;
  expUpper['A']; // error: prop-missing

  declare const expInter: ExportedBadInter;
  expInter['a']; // error: prop-missing

  declare const expStrLitOrNum: ExportedStrLitOrNum;
  expStrLitOrNum[1] as string; // ok: `[key: number]` is kept across export
  expStrLitOrNum['a']; // error: prop-missing

  declare const expIface: ExportedBadIface;
  expIface['a']; // error: prop-missing

  declare const expMultiIface: ExportedMultiIface;
  expMultiIface['a'] as string; // ok
  expMultiIface['a'] as number; // error: string ~> number

  declare const expClass: ExportedBadClass;
  expClass['a']; // error: prop-missing

  declare const expMultiClass: ExportedMultiClass;
  expMultiClass['a'] as string; // ok
  expMultiClass['a'] as number; // error: string ~> number

  declare const libBanned: LibBanned;
  libBanned['a']; // error: prop-missing
  declare const libIface: LibIface;
  libIface['a']; // error: prop-missing
  declare const libClass: LibClass;
  libClass[1]; // error: prop-missing
  declare const modBanned: ModBanned;
  modBanned['x']; // error: prop-missing

  // Exported `this`-referencing keys must not panic in `type_sig_merge`
  declare const expSelfKeyof: ExportedSelfKeyof;
  expSelfKeyof.k as string; // ok
  declare const expSelfField: ExportedSelfField;
  expSelfField.f['any'] as number; // ok

  // Cross-file cyclic indexer key must NOT poison `CycleCfg` to `any`
  declare const cycleCfg: CycleCfg;
  cycleCfg.foo as string; // ok
  cycleCfg.foo as number; // error: string ~> number (proves CycleCfg is not `any`)

  // Merged interfaces with ignored aliased literal indexers do not emit merge conflicts
  interface MergeIgnoredAlias {
    [key: AliasLit]: boolean; // error
    [key: string]: string;
  }
  interface MergeIgnoredAlias {
    [key: AliasLit]: number; // error
    [key: string]: string;
  }

  // Opaque brands & collapsed empty/disjoint branded intersections
  declare opaque type OpaqueBrand;
  type BadOpaqueBrandInter = {[key: 'a' & OpaqueBrand]: number}; // error

  type OkDisjointBranded1 = {[key: 'a' & (number & {__brand: 1})]: number}; // ok (empty)
  type OkDisjointBranded2 = {[key: 1 & (string & {__brand: 1})]: number}; // ok (empty)
  type OkDisjointBranded3 = {[key: true & (string & {__brand: 1})]: number}; // ok (empty)
  type OkCollapsedBrand1 = {[key: 'a' & (empty & {__brand: 1})]: number}; // ok (empty)
  type OkCollapsedBrand2 = {[key: 'a' & (number & string & {__brand: 1})]: number}; // ok (empty)
  type OkCollapsedBrand3 = {[key: 'a' & ('b' & 'c' & {__brand: 1})]: number}; // ok (empty)
}

// --- Keys known once resolved keep only their members that are not literal, as in TypeScript ---
{
  declare const fromAlias: FromAliasUnion;
  fromAlias['a']; // error: prop-missing
  fromAlias as {}; // ok: exact empty object
  declare const fromKeyof: FromKeyof;
  fromKeyof['a']; // error: prop-missing
  declare const fromIndexed: FromIndexedAccess;
  fromIndexed['x']; // error: prop-missing
  declare const fromCond: FromCond;
  fromCond['a']; // error: prop-missing

  type AliasLitOrNum = 'a' | number;
  type FromAliasLitOrNum = {[key: AliasLitOrNum]: string}; // error
  declare const fromAliasLitOrNum: FromAliasLitOrNum;
  fromAliasLitOrNum[1] as string; // ok: `[key: number]` is kept
  fromAliasLitOrNum['a']; // error: prop-missing

  type AliasMulti = {[key: AliasLit]: number, [key: string]: string}; // error on AliasLit
  declare const aliasMulti: AliasMulti;
  aliasMulti['a'] as string; // ok: [key: AliasLit] ignored, falls through to [key: string]
  aliasMulti['a'] as number; // error: string ~> number

  type AliasInexact = {[key: AliasLit]: number, ...}; // error
  ({a: 1}) as AliasInexact; // ok: inexactness preserved

  type AliasValueGeneric<V> = {[key: AliasLit]: V}; // error
  declare const aliasValueGeneric: AliasValueGeneric<number>;
  aliasValueGeneric['a']; // error: prop-missing

  type StrAlias = string;
  type OkStrAlias = {[key: StrAlias]: number}; // ok
  declare const okStrAlias: OkStrAlias;
  okStrAlias['a'] as number; // ok (indexer NOT dropped)

  // As in TypeScript, a key that reads its own type reads it without the index signature. Once
  // resolved, the keys of `SelfKeyed` include `string`, so the key is not reported.
  type SelfKey = keyof SelfKeyed | 'lit' | number;
  type SelfKeyed = {[key: SelfKey]: string, a: 1};
  declare const selfKeyed: SelfKeyed;
  selfKeyed[1] as string; // ok
  selfKeyed.lit; // error: prop-missing

  // A key that reads a value of its component is left to the forcing that waits for the
  // component, so the index signature is kept
  declare const valueKeyed: {[key: ValueKey]: number};
  const valueKeyedCopy = {...valueKeyed};
  type ValueKey = keyof typeof valueKeyedCopy;
  valueKeyed.foo as number; // ok
}

// --- A type whose keys are known once resolved relates as the object type it wraps ---
{
  // The variance of a type parameter is checked through the object type it wraps
  type VarianceKey = string;
  type CovariantValue<out X> = {[key: VarianceKey]: X}; // error: incompatible-variance

  // The object type is unified in place of its wrapper, as an object type keyed by `string` is
  type UnifiedKey = string;
  declare const takesReadonly: (v: {filters: {readonly [key: UnifiedKey]: number}}) => void;
  declare const writable: {filters: {[key: UnifiedKey]: number}};
  takesReadonly(writable); // ok
}

// --- An instantiated key keeps what its declaration keeps, as in TypeScript ---
{
  declare const genAlias: BadGenericAliasBounded<'a'>;
  genAlias['a']; // error: prop-missing

  type LitOrParam<T extends number> = {[key: AliasLit | T]: number}; // error
  declare const litOrParam: LitOrParam<number>;
  litOrParam[1] as number; // ok: `[key: number]` is kept
  litOrParam.a; // error: prop-missing

  // The key is decided as declared: its instantiation, which would instantiate `Expanding`
  // without end, is not resolved
  type Expanding<X> = {[key: Expanding<Array<X>>['a']]: X, a: 'x' | number}; // error
  declare const expanding: Expanding<string>;
  expanding[1] as string; // ok
}

// --- Keys known once resolved, written beside a spread ---
{
  type AliasSpread = {...{foo: boolean}, [key: AliasLit]: number}; // error
  declare const aliasSpread: AliasSpread;
  aliasSpread.foo as boolean; // ok
  aliasSpread['a']; // error: prop-missing

  type AliasHeadLitOrNum = 'a' | number;
  type AliasHeadSpread = {[key: AliasHeadLitOrNum]: string, ...{foo: boolean}}; // error
  declare const aliasHeadSpread: AliasHeadSpread;
  aliasHeadSpread.foo as boolean; // ok
  aliasHeadSpread[1] as string; // ok: `[key: number]` is kept
  aliasHeadSpread['a']; // error: prop-missing

  type SpreadStrAlias = string;
  type StrAliasSpread = {...{foo: boolean}, [key: SpreadStrAlias]: number}; // ok
  declare const strAliasSpread: StrAliasSpread;
  strAliasSpread['a'] as number; // ok (indexer NOT dropped)
}

// --- Keys known once resolved, in interfaces and declare classes ---
{
  type IfaceLitOrNum = 'a' | number;
  interface AliasIface {
    [key: IfaceLitOrNum]: string; // error
  }
  declare const aliasIface: AliasIface;
  aliasIface[1] as string; // ok: `[key: number]` is kept
  aliasIface['a']; // error: prop-missing

  interface AliasMultiIface {
    [key: AliasLit]: number; // error
    [key: string]: string;
  }
  declare const aliasMultiIface: AliasMultiIface;
  aliasMultiIface['a'] as string; // ok: [key: AliasLit] ignored, falls through to [key: string]

  // A polymorphic interface is the constructor of its type applications, so it is not wrapped,
  // and keeps its index signatures as declared.
  interface AliasGenericIface<V> {
    [key: AliasLit]: V; // error
  }
  declare const aliasGenericIface: AliasGenericIface<number>;
  aliasGenericIface['a'] as number; // ok

  declare class AliasDeclClass {
    [key: AliasLit]: number; // error
    m(): void;
  }
  declare const aliasDeclClass: AliasDeclClass;
  aliasDeclClass.m(); // ok
  aliasDeclClass['a']; // error: prop-missing

  type AliasInlineIface = interface {[key: AliasLit]: number}; // error
  declare const aliasInlineIface: AliasInlineIface;
  aliasInlineIface['a']; // error: prop-missing

  type IfaceStrAlias = string;
  interface StrAliasIface {
    [key: IfaceStrAlias]: number; // ok
  }
  declare const strAliasIface: StrAliasIface;
  strAliasIface['a'] as number; // ok (indexer NOT dropped)

  declare class KeyofThisDecl {
    k: string;
    [key: keyof this]: number; // error: keyof this is 'k'
  }
  declare const keyofThisDecl: KeyofThisDecl;
  keyofThisDecl.k as string; // ok
  keyofThisDecl['x']; // error: prop-missing, the index signature is ignored
  declare class IndexedThisDecl {
    k: string;
    [key: this['k']]: number; // ok: this['k'] is string
  }
  declare const indexedThisDecl: IndexedThisDecl;
  indexedThisDecl['x'] as number; // ok (indexer NOT dropped)
}
