// A libdef with Flow strictness, like the builtin `Iterator` declarations.
declare class Base<TNext> {
  next(...[value]: [] | [TNext]): void;
}
declare class Impl<TNext> extends Base<TNext> {
  next(value?: TNext): void;
}
declare class Wrong<TNext> extends Base<TNext> {
  next(value?: number): void; // ERROR
}
