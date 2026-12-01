// The statics of a class of an intersection, here behind an alias of an alias, are those of its
// first member that has statics, as the speculation over the members finds them.
declare class Rec<T> {
  static (): RecOf<{a: string}>;
  static defaultProps: {b: number};
}
type RecOfImpl<T> = Rec<T> & T;
type RecOf<T> = RecOfImpl<T>;
declare const Factory: Class<RecOf<{a: string}>>;

declare function returnOf<R>(f: () => R): R;
const made = returnOf(Factory); // error
made.a as string;

declare const returned: ReturnType<typeof Factory>;
returned.a as string;

declare function defaultPropsOf<D>(c: {defaultProps: D, ...}): D;
defaultPropsOf(Factory).b as number; // error

type DefaultPropsOf<C> = C extends {defaultProps: infer D, ...} ? D : empty;
declare const defaults: DefaultPropsOf<typeof Factory>;
defaults.b as number;
