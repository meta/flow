// Reduced from `MergeDeep` in type-fest's `merge-deep.d.ts`. `PickRestType` recurses through
// `ArrayTail` with a member that holds, inside a mapped type, the `infer Tail` of an earlier
// evaluation of `_ArrayTail` that was kept abstract. TypeScript accepts every case in this file.

type UnknownArray = readonly unknown[];
type If<C extends boolean, T, F> = C extends true ? T : F;
type IsArrayReadonly<T extends UnknownArray> = T extends unknown[] ? false : true;
type _ArrayTail<TArray extends UnknownArray> = TArray extends readonly [unknown?, ...infer Tail]
  ? keyof TArray & `${number}` extends never // ERROR (TypeScript accepts)
    ? TArray extends readonly [] ? [] : TArray
    : Tail
  : [];
type ReadonlyArrayTail<TArray extends UnknownArray> = _ArrayTail<TArray> extends infer Result
  ? If<IsArrayReadonly<TArray>, Readonly<Result>, Result>
  : never;
type Writable<TArray extends UnknownArray> = {-readonly [Key in keyof TArray]: TArray[Key]};
type ArrayTail<TArray extends UnknownArray> = TArray extends unknown
  ? keyof TArray & `${number}` extends never // ERROR (TypeScript accepts)
    ? []
    : Writable<ReadonlyArrayTail<TArray>>
  : never;
type PickRestTypeHelper<Tail extends UnknownArray, Type> = Tail extends [] ? Type : PickRestType<Tail>;
type PickRestType<Type extends UnknownArray> = number extends Type['length']
  ? PickRestTypeHelper<ArrayTail<Type>, Type>
  : [];
type TypeNumberOrType<Type extends UnknownArray> = Type[number] extends never ? Type : Type[number];
export type PickRestTypeFlat<D extends UnknownArray> = TypeNumberOrType<PickRestType<D>>;
