// @flow

type Getter<D, V> = (d: D) => V;

// 1. Direct homomorphic mapped type over ReadonlyArray<...>
export function getValues<
  D,
  Getters extends ReadonlyArray<Getter<D, unknown>>,
>(d: D, getters: Getters): {[K in keyof Getters]: ReturnType<Getters[K]>} {
  return getters.map(g => g(d)) as any;
}

// 2. Indirect homomorphic mapped type through local type alias (adsCreateSelector pattern)
type SelectorInputs<S> = ReadonlyArray<(...args: ReadonlyArray<empty>) => S>;
type SelectFn<Val, Selectors extends ReadonlyArray<(...args: ReadonlyArray<empty>) => unknown>> = (
  ...rest: {[K in keyof Selectors]: ReturnType<Selectors[K]>}
) => Val;

export function createSelector<
  Val,
  Selectors extends SelectorInputs<unknown>,
>(inputs: Selectors, fn: SelectFn<Val, Selectors>): () => Val {
  return () => null as any;
}

// 3. Mutable Array<T> rest-parameter bound (withMutationLogging / evaluate pattern)
export function wrapAsync<
  T,
  TArgs extends Array<T>,
  TReturn,
  TFunc extends (...rest: TArgs) => Promise<TReturn>,
>(fn: TFunc): (...rest: TArgs) => Promise<TReturn> {
  return (...args: TArgs) => fn(...args);
}

// 4. Function type inside object type alias (WAWebGetters computed pattern)
export type GetterFactories<T> = Readonly<{
  computed: <
    D extends T,
    V,
    GetterTuples extends ReadonlyArray<Getter<D, unknown>>,
  >(
    v0: (v: {[K in keyof GetterTuples]: ReturnType<GetterTuples[K]>}) => V,
    v1: GetterTuples,
  ) => Getter<D, V>,
}>;

// 5. Negative: already has `| []` — must remain untouched
export function alreadyFixed<T extends ReadonlyArray<unknown> | []>(
  xs: T,
): {[K in keyof T]: T[K]} {
  return xs as any;
}

// 6. Negative: rest param mutated or escaped in body — must NOT be widened to ReadonlyArray
export function mutatesRest<TArgs extends Array<unknown>>(...args: TArgs): void {
  args.push(1);
}

declare function mutateArray(xs: Array<unknown>): void;
export function escapesRest<TArgs extends Array<unknown>>(...args: TArgs): void {
  mutateArray(args);
}

export function mutatesInnerRest<
  T,
  TArgs extends Array<T>,
  TFunc extends (...rest: TArgs) => void,
>(fn: TFunc): (...args: TArgs) => void {
  return (...args: TArgs) => {
    args.push(args[0]);
    fn(...args);
  };
}
