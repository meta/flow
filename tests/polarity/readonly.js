type Valid1<out T> = Readonly<{foo: T}>; // ok
type Valid2<in T> = Readonly<{foo: (x: T) => void}>; // ok
type Invalid1<out T> = Readonly<{foo: (x: T) => void}>; // error
type Invalid2<in T> = Readonly<{foo: T}>; // error

type TriggersEval<out T extends {...}> = Readonly<{...T}>; // no error: the generic EvalT is stuck

type Pair<A, B> = {a: A, f: (x: B) => void};
type BadPair<out T> = Readonly<Pair<T, T>>; // error on second T, not first T

type WrapUnion<A> = A | {x: A};
type BadWrapUnion<in T> = Readonly<WrapUnion<{readonly a: T}>>; // 1 error on T, no duplicate
type BadWrapMutable<out T> = Readonly<WrapUnion<{a: T}>>; // error on T: x.a is mutable

type Id<A> = A;
type GoodId<out T> = Readonly<Id<{a: T}>>; // ok: shallow Readonly passes through Id
type BadId<out T> = Readonly<Id<{f: (x: T) => void}>>; // error on T

type ROInline<out T> = Readonly<interface {foo: T}>; // ok
interface BaseIface<A> {foo: A}
type ROExtends<out T> = Readonly<interface extends BaseIface<T> {}>; // ok

type WithDefault<A, B = (x: A) => void> = {a: A, b: B};
type BadDefault<out T> = Readonly<WithDefault<T>>; // error on T

type Tree<A> = {value: A, children: ReadonlyArray<Readonly<Tree<A>>>};
type ROTree<out T> = Readonly<Tree<T>>; // ok

type GS<A> = {get x(): A, set x(v: A): void};
type ROGS<out T> = Readonly<GS<T>>; // ok
type ROGSInline<out T> = Readonly<{get x(): T, set x(v: T): void}>; // ok

type WriteOnly<A> = {writeonly x: A};
type ROW<in T> = Readonly<WriteOnly<T>>; // ok
type ROWInline<in T> = Readonly<{writeonly x: T}>; // ok

opaque type OpaqueObj<T>: {a: T} = {a: T};
type ROOpaque<out T> = Readonly<OpaqueObj<T>>; // ok

type ValidContra<in T> = (x: Readonly<{a: T}>) => void; // ok
type BadContra<out T> = (x: Readonly<{a: T}>) => void; // error on T
type BadBox<out T> = {box: Readonly<{a: T}>}; // error on T
type BadBareIn<in T> = Readonly<T>; // error on T
type BadBareOut<out T> = (x: Readonly<T>) => void; // error on T

type BadBoundNoDup<T extends () => void> = Readonly<T>; // ok: no spurious invalid-object-kit
{
  type NoInfer<in X> = (x: X) => void;
  type BadShadow<out T> = NoInfer<T>; // error: local NoInfer must not shadow TypeAppT
}

type BadWriteOnlyTuple<in T> = Readonly<[writeonly a: T]>; // error: Readonly keeps tuple element readable
type IdArr<A extends ReadonlyArray<unknown>> = A;
type BadIdArr<in T> = Readonly<IdArr<Array<T>>>; // error
type MyPartial<A extends {...}> = Partial<A>;
type BadMyPartial<in T> = Readonly<MyPartial<{a: T}>>; // error
type BadDirectPartial<in T> = Readonly<Partial<{a: T}>>; // error
type WrapMapped<A> = {nested: {[K in 'a']: A}};
type BadWrapMapped<out T> = Readonly<WrapMapped<T>>; // error: nested.a is mutable
type KeyStr = string;
type BadNoInferIndexer<out T> = NoInfer<{[k: KeyStr]: T}>; // error
type BoundLeak<out B, A extends {readonly f: (x: B) => void}> = {a: A, readonly b: B};
type OkBoundLeak<out T> = Readonly<BoundLeak<T, {readonly f: (x: unknown) => void}>>; // ok
type ChainedId<in B, A extends B> = A;
type OkChainedId<in T> = Readonly<ChainedId<T, empty>>; // ok
type SpreadTup<A extends ReadonlyArray<unknown>> = [...A];
type OkSpreadTup<out T> = Readonly<SpreadTup<Array<T>>>; // ok
type ROInnerSpread<A extends ReadonlyArray<unknown>> = {x: Readonly<[...A]>};
type OkROInnerSpread<out T> = Readonly<ROInnerSpread<Array<T>>>; // ok
type OkWriteOnlyMappedInline<in T> = Readonly<{writeonly [K in 'a']: T}>; // ok
