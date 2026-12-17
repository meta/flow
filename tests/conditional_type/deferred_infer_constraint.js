// Deferred conditional types with `infer` over a union-bounded or stuck-conditional-bounded
// type parameter (matching TypeScript `getConstraintFromConditionalType`):
// - Distributive constraint evaluates the conditional on the type parameter's bound (with
//   `for_constraint = true`, discarding `empty`), preferred when available.
// - Default constraint substitutes `infer` type parameters with their bounds (`unknown` when
//   unconstrained), used as fallback when no distributive constraint is available.

// 1. `@types/node` `stream.compose` pattern: contravariant `infer I` in union bound.
{
  interface Iter<out O> {
    next(): O;
  }
  interface Readable extends Iter<string | number> {
    read(): string | number;
  }
  type Source<O> = Readable | Iter<O>;
  type Gen<I, O> = (source: Iter<I>) => Iter<O>;
  type Transform<S extends TransformSource<any>, O> = S extends
    | Source<infer I>
    | Gen<any, infer I>
    ? Gen<I, O>
    : empty;
  type TransformSource<O> = Source<O> | Transform<any, O>;

  declare function compose<
    S extends Source<any> | Transform<any, any>,
    T1 extends Transform<S, any>,
    T2 extends Transform<T1, any>,
  >(source: S, t1: T1, t2: T2): void; // ok

  // Concrete Iter<string | number> still errors when passed to TransformSource<any> (matches TypeScript).
  declare function badConcrete<T extends Transform<Iter<string | number>, any>>(): Transform<T, any>; // ERROR
}

// 2. Contravariant `infer` with union bound vs explicit `infer` bound.
{
  type Box<out T> = Readonly<{v: T}>;
  type UnboxFn<S extends Box<string> | Box<number>> =
    S extends Box<infer I> ? (x: I) => void : empty;

  function toUnknown<S extends Box<string> | Box<number>>(fn: UnboxFn<S>): (x: unknown) => void {
    return fn; // ERROR: dist_bound is ((x: string) => void) | ((x: number) => void)
  }
  function toStrNum<S extends Box<string> | Box<number>>(fn: UnboxFn<S>): (x: string | number) => void {
    return fn; // ERROR: contravariant parameter cannot be widened to string | number
  }
  function toEmpty<S extends Box<string> | Box<number>>(fn: UnboxFn<S>): (x: empty) => void {
    return fn; // ok
  }

  type WithInferBound<T> = T extends {a: infer I extends string, ...} ? (x: I) => void : empty;
  function boundStr<T>(x: WithInferBound<T>): (x: string) => void {
    return x; // ok
  }
  function boundUnk<T>(x: WithInferBound<T>): (x: unknown) => void {
    return x; // ERROR: string ~> unknown
  }
}

// 3. Non-distributive tuple `[S] extends [Box<infer I>]` over a union-bounded generic.
{
  type Box2<out T> = Readonly<{v: T}>;
  type NonDistFn<S extends Box2<string> | Box2<number>> =
    [S] extends [Box2<infer I>] ? (x: I) => void : empty;
  type NonDistCov<S extends Box2<string> | Box2<number>> =
    [S] extends [Box2<infer I>] ? I : empty;

  function nonDistToUnk<S extends Box2<string> | Box2<number>>(
    fn: NonDistFn<S>,
  ): (x: unknown) => void {
    return fn; // ok
  }
  function nonDistCovToStr<S extends Box2<string> | Box2<number>>(
    x: NonDistCov<S>,
  ): string | number {
    return x; // ERROR: unknown ~> string | number (not distributive)
  }
}

// 4. Soundness checks: upper-side deferral, `empty` distributive constraint discarded,
//    and `for_constraint` reverse overlap check.
{
  type WithInfer<T> = T extends {a: infer I, ...} ? I : empty;
  function upperInfer<T extends {a: string, ...} | {a: number, ...}>(): WithInfer<T> {
    return 'hi'; // ERROR: deferred
  }

  type WithB<T> = T extends {b: infer _B, ...} ? T : empty;
  function emptyDistDiscarded<T extends {a: number, ...} | {c: boolean, ...}>(
    x: WithB<T>,
  ): boolean {
    return x; // ERROR: distributive constraint is `empty` and must be discarded
  }

  type HasA<T> = T extends {a: infer _I, ...} ? 'yes' : 'no';
  function forConstraintOverlap<T extends {a?: string, ...}>(x: HasA<T>): 'no' {
    return x; // ERROR: `{a: _}` overlaps `{a?: string}`
  }
  function forConstraintOverlapOk<T extends {a?: string, ...}>(x: HasA<T>): 'yes' | 'no' {
    return x; // ok
  }
}

// 5. Implicit instantiation walk uses the lazy distributive -> default upper bound:
//    including opaque/nominal targets, tuple elements, and empty distributive discard.
{
  type Props<C> = C extends (p: infer P) => unknown ? P : empty;
  declare function takeBox<T>(x: {a: T, ...}): T;
  function inferThroughDistributive<
    C extends ((p: {a: number, ...}) => unknown) | ((p: {a: number, b: string, ...}) => unknown),
  >(props: Props<C>) {
    const n = takeBox(props);
    n as number; // ok
    n as string; // ERROR: number ~> string
  }

  opaque type OpaqueBox<T> = {value: T};
  declare function unwrapOpaque<T>(x: OpaqueBox<T>): T;
  function inferThroughOpaqueTarget<
    C extends ((p: OpaqueBox<number>) => string) | ((p: OpaqueBox<number>) => boolean),
  >(props: Props<C>) {
    const n = unwrapOpaque(props);
    n as number; // ok
    n as string; // ERROR: number ~> string
  }

  type RestOrEmpty<A extends ReadonlyArray<unknown>> =
    A extends Readonly<[unknown, ...infer Tail]> ? [A, Tail] : empty;
  declare function unpackPair<X, Y>(x: Readonly<[X, Readonly<[Y]>]>): [X, Y];
  function inferAfterPartialDefaultFailure<
    Tail extends Readonly<[string, number]> | Readonly<[boolean, number]>,
  >(r: RestOrEmpty<Tail>) {
    const [head, elem] = unpackPair(r);
    head as Readonly<[string, number]> | Readonly<[boolean, number]>; // ok
    elem as number; // ok
    elem as string; // ERROR: number ~> string
  }

  type WithB2<T> = T extends {b: infer _B, ...} ? T : empty;
  declare function takeC<U>(x: {c: U, ...}): U;
  function emptyDistributiveNotWalked<T extends {a: number, ...} | {d: string, ...}>(
    x: WithB2<T>,
  ) {
    takeC(x); // ERROR: empty distributive constraint is discarded
  }
}

// 6. Single-bounded generics (`ComponentProps`, `MapRelayProps`, `Parameters`, `ReturnType`,
//    `any`-bounded generics, rest parameters) keep their existing eager evaluation.
{
  type FragmentType = {readonly __opaque: string};
  type $FragmentRef<T> = {readonly $fragmentSpreads: T['$fragmentType'], ...};
  type MapRelayProps<Props> = {[K in keyof Props]: MapRelayProp<Props[K]>};
  type MapRelayProp<T> = [readonly t: T] extends [
    readonly t: ReadonlyArray<infer V extends {readonly $fragmentType: FragmentType, ...}>,
  ]
    ? ReadonlyArray<$FragmentRef<V>>
    : T;
  type MyCompProps<T> =
    T extends component(...infer P extends {...}) ? P : {readonly ref?: number, ...};

  type Params = {query: ?string};
  function relayMapProps<
    Props extends Readonly<{params: Params, ...}>,
    TComponent extends component(...Props),
  >(x: MapRelayProps<MyCompProps<TComponent>>): Readonly<{params: Params, ...}> {
    return x; // ok
  }

  function emptyCompProps<TComponent extends component(...empty)>(
    x: MyCompProps<TComponent>['queries'],
  ): empty {
    return x; // ok
  }

  type ExtensionsFrom<Config> = Config extends Readonly<{
    extensions?: infer E extends ?Readonly<{[key: string]: unknown}>,
    ...
  }>
    ? E
    : null;
  function anyBoundedGeneric<Config extends any>(
    x: ExtensionsFrom<Config>,
  ): Readonly<{[key: string]: unknown}> {
    return x; // ok
  }

  type ParamsOf<T> = T extends (...args: infer P) => unknown ? P : empty;
  type RetOf<T> = T extends (...args: ReadonlyArray<empty>) => infer R ? R : empty;
  function singleBoundedFn<F extends (...args: ReadonlyArray<empty>) => unknown>(
    func: F,
  ): (...args: ParamsOf<F>) => RetOf<F> {
    return (...args: ParamsOf<F>) => func(...args); // ok
  }
}

// 7. Regression tests for adversarial edge cases:
//    - recursive union AnyError cutoff discarded from dist_bound
//    - distributive `T extends infer U ? [U, U] : empty` stays deferred
//    - dist_bound containing a stuck conditional is discarded (`HasA<T> ~> HasA<U>`)
//    - permissive `for_constraint` overlap on `...infer Tail` and dependent `infer` bounds
//    - dist probe cache rollback does not swallow real user errors
//    - dist probe inside speculation does not abort enclosing branch
//    - operations (`x.v`, `{v} = x`, `f()`, `t[0]`) and `walk.rs` use dist_bound first
//    - `?T`, `x != null`, `NonNullable` work on deferred conditionals
//    - backward-referencing `infer` bounds resolve without skolem leak
{
  // Recursive AnyError cutoff discarded:
  type RecNode = {readonly a: RecNode, ...} | {readonly b: number, ...};
  type RecReal<T> = T extends {readonly a: infer U, ...}
    ? U extends {readonly c: infer C, ...}
      ? C
      : RecReal<U>
    : string;
  function recCutoffNotAny<T extends RecNode>(x: RecReal<T>): boolean {
    return x; // ERROR: must not become AnyError (`string` ~> `boolean`)
  }

  // Distributivity preserved for `T extends infer U ? [U, U] : empty`:
  type DistPair<T> = T extends infer U ? [U, U] : empty;
  function distPairUnsound<T extends string | number>(x: [T, T]): DistPair<T> {
    return x; // ERROR: deferred
  }
  function distPairOk<T extends string | number>(x: DistPair<T>): [string, string] | [number, number] {
    return x; // ok
  }

  // Stuck conditional discarded from dist_bound:
  type HasAFn<T> = T extends {a: infer I, ...} ? (x: I) => void : empty;
  type Id<T> = T;
  function noCrossCondDist<U, T extends U | {b: number, ...}>(x: Id<HasAFn<T>>): HasAFn<U> {
    return x; // ERROR: must not relate via dist_bound
  }

  // Permissive `for_constraint` overlap on `...infer Tail` and dependent `infer` bounds:
  type RestCheck<T> = T extends Readonly<[string, ...infer Tail]> ? 'yes' : 'no';
  function restOverlap<T extends ReadonlyArray<string> | number>(x: RestCheck<T>): 'no' {
    return x; // ERROR: overlaps Readonly<[string, ...]>
  }
  type DepPair<A extends 'x' | 'y', B extends A> = {
    readonly a: A,
    readonly fn: (x: B) => void,
  };
  type HasDepPair<T> = T extends DepPair<infer A, infer B> ? 'yes' : 'no';
  function depPairOverlap<
    T extends {readonly a: 'x' | 'y', readonly fn?: (x: 'x' | 'y') => void} | number,
  >(x: HasDepPair<T>): 'no' {
    return x; // ERROR: overlaps DepPair
  }

  // Dist probe rolls back caches without swallowing real errors:
  type BadIndexed<O> = O['missing'];
  type Trigger<S> = S extends {a: infer I extends any, ...}
    ? I extends string
      ? BadLocal
      : number
    : number;
  type BadLocal = BadIndexed<{x: number}>;
  function triggerDist<T extends {a: string, ...} | {b: number, ...}>(t: Trigger<T>): number {
    return t; // ok
  }
  function realErrorSurvives(y: BadLocal): string {
    return y; // ERROR: prop-missing on BadLocal must not be swallowed
  }

  // Dist probe inside speculation does not abort enclosing branch:
  type BadDist<T> = T extends {a: infer I extends any, ...} ? I['nope'] : empty;
  type Wrap<T> = (x: BadDist<T>) => void;
  function insideSpec<T extends {a: {x: number}, ...} | {b: number, ...}>(
    f: (x: number) => void,
  ): Wrap<T> | ((x: boolean) => void) {
    return f; // ok
  }

  // Operations and walk.rs use dist_bound first:
  type Box3<out T> = Readonly<{v: T}>;
  type WrapObj<S> = S extends Box3<infer I> ? {v: I} : empty;
  type WrapFn<S> = S extends Box3<infer I> ? () => I : empty;
  type WrapTup<S> = S extends Box3<infer I> ? [I] : empty;
  function opProp<S extends Box3<string> | Box3<number>>(x: WrapObj<S>): string | number {
    return x.v; // ok
  }
  function opDestruct<S extends Box3<string> | Box3<number>>(x: WrapObj<S>): string | number {
    const {v} = x;
    return v; // ok
  }
  function opCall<S extends Box3<string> | Box3<number>>(f: WrapFn<S>): string | number {
    return f(); // ok
  }
  function opIndex<S extends Box3<string> | Box3<number>>(t: WrapTup<S>): string | number {
    return t[0]; // ok
  }
  declare function takeBounded<U extends string | number>(x: Readonly<{v: U}>): U;
  function walkBounded<S extends Box3<string> | Box3<number>>(x: WrapObj<S>) {
    takeBounded(x) as string | number; // ok
  }
  type TagA<X> = Readonly<{tag: 'a', v: X}>;
  type TagB<X> = Readonly<{tag: 'b', v: X}>;
  type ExtractTag<S> = S extends Box3<infer I> ? TagA<I> | TagB<I> : empty;
  declare function unwrapTag<U>(x: TagA<U> | TagB<U>): U;
  function walkUnionTarget<S extends Box3<string> | Box3<number>>(x: ExtractTag<S>) {
    unwrapTag(x) as string | number; // ok
  }

  // Nullish refinement on deferred conditional with union dist_bound:
  type UnboxNull<S> = S extends Box3<infer I> ? I | null : empty;
  function refineNull<S extends Box3<string> | Box3<number>>(x: UnboxNull<S>): string | number {
    if (x != null) {
      return x; // ok
    }
    return 'fallback';
  }

  // Backward-referencing infer bounds resolve without skolem leak:
  type BackPair<A extends B, B extends string> = [A, B];
  type BackF<T> = T extends BackPair<infer X, infer Y> ? (x: X) => void : empty;
  function backRefBound<T>(fn: BackF<T>): (x: string) => void {
    return fn; // ok
  }
}
