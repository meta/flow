export type OptionDesc = {
  readonly type: 'string' | 'boolean',
  readonly multiple?: boolean | void,
  readonly default?: string | boolean | void,
};
export type OptionsConfig = {
  readonly [longOption: string]: OptionDesc,
};
export type Config = {
  readonly options?: OptionsConfig | void,
};

type NeedsOptions<O extends OptionsConfig> = O;
type NeedsDesc<D extends OptionDesc> = D;
type NeedsString<S extends string> = S;
type NeedsRec<V extends {readonly [key: string]: unknown}> = V;

// `util.parseArgs` `ParsedValues` / `TokenForOptions` pattern (also exercised via type_sig_merge).
export type ParsedValues<T extends Config> =
  T['options'] extends OptionsConfig
    ? NeedsOptions<T['options']> & {
        [LongOption in keyof T['options']]: NeedsDesc<
          T['options'][LongOption],
        >['type'] extends 'string'
          ? string
          : boolean,
      }
    : {};

export type ParsedOptionKeys<T extends Config> =
  T['options'] extends OptionsConfig ? keyof NeedsOptions<T['options']> : empty;

export type TokenForOptions<
  T extends Config,
  K extends keyof NonNullable<T['options']> = keyof NonNullable<T['options']>,
> = K extends unknown
  ? T['options'] extends OptionsConfig
    ? {name: K & string, desc: NeedsDesc<T['options'][K]>}
    : {name: string}
  : empty;

export type TupleWrapped<T extends Config> =
  [readonly _: T['options']] extends [readonly _: OptionsConfig]
    ? keyof NeedsOptions<T['options']>
    : empty;

export type ElemNarrow<T, K extends keyof T> =
  T[K] extends string ? NeedsString<T[K]> : empty;

export type Nested<T extends {readonly a?: {readonly b?: string}}> =
  T['a'] extends {readonly b?: string}
    ? T['a']['b'] extends string
      ? NeedsString<T['a']['b']>
      : empty
    : empty;

export type DoubleNarrow<
  T extends {
    readonly x?:
      | {readonly a: string, ...}
      | {readonly b: number, ...}
      | ({readonly a: string, ...} & {readonly b: number, ...}),
  },
> =
  T['x'] extends {readonly a: string, ...}
    ? T['x'] extends {readonly b: number, ...}
      ? [T['x']['a'], T['x']['b']]
      : empty
    : empty;

export type Box<X> = {get(): X, set(x: X): void};
export type InvariantNarrow<T extends {readonly k?: string | number}> =
  T['k'] extends string ? (x: Box<T['k']>) => Box<T['k']> : empty;

export type GenericPropMapped<U extends OptionsConfig | void, T extends {readonly v: U}> =
  T['v'] extends OptionsConfig ? NeedsRec<{[K in keyof T['v']]: T['v'][K]}> : empty;

export type Branded<T extends {readonly k?: string | number}> =
  T['k'] extends {__brand: 'Id'} ? T['k'] : empty;

// Distinct free type parameters must not collide under restrictive instantiation.
export type DistinctParams<
  U extends number | string,
  V extends string,
  T extends {readonly k: U},
> = T['k'] extends V ? NeedsString<T['k']> : empty;

export type DistinctArr<
  A extends number | string,
  B extends string,
  T extends {readonly k: Array<A>},
> = T['k'] extends Array<B> ? NeedsString<T['k'][number]> : empty;

export type DistinctSwap<
  A extends number | string,
  B extends string,
  T extends {readonly k: [A, B]},
> = T['k'] extends [B, A] ? NeedsString<T['k'][0]> : empty;

// Intersection constraints and bounded type-param constraints drop disjoint members.
type NeedsNum<N extends number> = N;
export type DoubleUnionNarrow<T extends {readonly x: string | number | boolean}> =
  T['x'] extends string | number
    ? T['x'] extends number | boolean
      ? NeedsNum<T['x']>
      : empty
    : empty;

type NeedsStrOrNum<X extends string | number> = X;
export type BoundedConstraintNarrow<
  V extends string | number,
  T extends {readonly k: string | boolean},
> = T['k'] extends V ? NeedsStrOrNum<T['k']> : empty;

// Inner binders shadowing constraint free variables must not capture them.
export type CaptureFn<T extends {readonly k: string | number}, U> =
  T['k'] extends U ? <U>() => T['k'] : 'FALSE';
export type CaptureMapped<T extends {readonly k: string | number}, U> =
  T['k'] extends U ? {[U in 'x']: T['k']} : 'FALSE';
export type CaptureByInfer<T extends {readonly k: string | number}, U, X> =
  T['k'] extends U
    ? [X] extends [infer U]
      ? [U, T['k']]
      : 'INNER_FALSE'
    : 'OUTER_FALSE';

// Contravariant (writeonly) tuple elements must not narrow.
export type ContraTuple<T extends {readonly k: string | number}> =
  [writeonly a: T['k']] extends [writeonly a: 'hello'] ? T['k'] : 'FALSE';

// Restrictive instantiation must preserve free vars in lazy interface/class property maps.
interface IBox<X> {
  readonly val: X;
}
class CBox<X> {
  readonly val: X;
  constructor(v: X) {
    this.val = v;
  }
}
interface HasStrVal {
  readonly val: string;
}
type OnlyIfFalse<B> = B extends HasStrVal ? 'IS_STR' : B;
type NeedsIsStr<X extends 'IS_STR'> = X;
export type LazyPropsInterface<U extends string, T extends {readonly k: IBox<U>}> =
  T['k'] extends OnlyIfFalse<IBox<U>> ? NeedsIsStr<T['k']> : 'FALSE';
export type LazyPropsClass<U extends string, T extends {readonly k: CBox<U>}> =
  T['k'] extends OnlyIfFalse<CBox<U>> ? NeedsIsStr<T['k']> : 'FALSE';

// Outer bare type-parameter narrowing on constraint must not be erased.
export type NarrowedSelfNonDist<X extends string | number, T extends {readonly k: X}> =
  [readonly _: X] extends [readonly _: string]
    ? T['k'] extends X
      ? NeedsString<T['k']>
      : 'INNER_FALSE'
    : 'OUTER_FALSE';
export type NarrowedSubNonDist<
  X extends string | number,
  Y extends X,
  T extends {readonly k: Y},
> =
  [readonly _: X] extends [readonly _: string]
    ? T['k'] extends X
      ? NeedsString<T['k']>
      : 'INNER_FALSE'
    : 'OUTER_FALSE';

// Narrowing an intersection member must prepend the constraint for property reads.
class CBase {
  readonly a: string | number = '';
}
export type ClassInterMember<
  T extends {readonly k: (CBase & {readonly b: boolean, ...}) | void},
> = T['k'] extends {readonly a: string, ...} ? NeedsString<T['k']['a']> : 'FALSE';

// Negative cases: must still error.
export type FalseBranchUnnarrowed<T extends Config> =
  T['options'] extends OptionsConfig ? {} : NeedsOptions<T['options']>; // error

export type ShadowedInfer<T extends {readonly k?: string | number}> =
  T['k'] extends {a: infer T} ? NeedsString<T['k']> : empty; // error

type AliasAny = any;
export type ExtendsAliasAny<T extends {readonly k?: string | number}> =
  T['k'] extends AliasAny ? NeedsString<T['k']> : empty; // error

type AliasUnknown = unknown;
export type ExtendsAliasUnknown<T extends {readonly k?: string | number}> =
  T['k'] extends AliasUnknown ? NeedsString<T['k']> : empty; // error

// Target position must not accept unnarrowed values.
type Put<A, B extends A> = B;
export type BadPut<T extends {readonly k?: string | number}> =
  T['k'] extends string ? Put<T['k'], number> : 'FALSE'; // error

export function targetWriteCheck<
  U extends string,
  T extends {readonly k: string | number},
>(
  box: T['k'] extends U
    ? {get(): T['k'], set(x: T['k']): void}
    : {get(): string, set(x: string | number): void},
): string {
  box.set(42); // error
  return box.get();
}

// Array subclasses must not be treated as disjoint from Array.
type NeedsBool<B extends boolean> = B;
class MyArr extends Array<number> {
  extra: string = '';
}
export type ArrToMyArr<T extends {readonly k: Array<number> | string}> =
  T['k'] extends MyArr ? NeedsBool<T['k']> : 'FALSE'; // error
export type MyArrToArr<T extends {readonly k: MyArr | string}> =
  T['k'] extends Array<number> ? NeedsBool<T['k']> : 'FALSE'; // error

// Outer bare-tparam narrowing inside nested containers must be preserved.
export type NarrowedInObj<
  X extends string | number,
  T extends {readonly k: {readonly a: X}},
> =
  [readonly _: X] extends [readonly _: string]
    ? T['k'] extends {readonly a: X}
      ? NeedsString<T['k']['a']>
      : 'INNER_FALSE'
    : 'OUTER_FALSE';

export type NarrowedInUnion<
  X extends string | number,
  T extends {readonly k: X},
> =
  [readonly _: X] extends [readonly _: string]
    ? T['k'] extends (X | 'lit')
      ? NeedsString<T['k']>
      : 'INNER_FALSE'
    : 'OUTER_FALSE';

// Disjoint generic union member collapses to empty rather than GenericT(bound = empty).
type DistNum<X> = X extends number ? 'NUM' : 'NOT_NUM';
type NeedsNotNum<X extends 'NOT_NUM'> = X;
export type DisjointGenericUnion<
  U extends number,
  T extends {readonly k: U | string},
> = T['k'] extends string ? NeedsNotNum<DistNum<T['k']>> : 'OUTER';

// Outer narrowing survives inner distributive rebindings (mapped types / distributive conditionals).
export type MappedOuterT<T extends {readonly k?: string}> =
  T['k'] extends string ? {[P in keyof T]: NeedsString<T['k']>} : empty;

export type DistKeyAfterIndexed<
  T extends {a: string, b: number},
  K extends keyof T,
> = T[K] extends string ? (K extends 'a' ? NeedsString<T[K]> : empty) : empty;

// `renders?` accepts booleans/nullish, so `boolean` must not be treated as disjoint.
declare component Comp();
type NeedsNever<X extends empty> = X;
export type RendersBoolCollapse<T extends {readonly k: boolean}> =
  T['k'] extends renders? Comp ? NeedsNever<T['k']> : 'FALSE'; // error
