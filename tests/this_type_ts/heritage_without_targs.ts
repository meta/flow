// A heritage clause that names a generic class or interface without type arguments takes its
// defaults, and its `this` is the derived type's, as with type arguments.

declare class Base<T = string> {
  self(): this;
  value: T;
}
interface Derived extends Base {
  self(): this;
}
interface DerivedApp extends Base<string> {
  self(): this;
}

interface Chain<T = number> {
  next(): this;
  value: T;
}
declare class Impl implements Chain {
  next(): this;
  value: number;
}
declare class WrongImpl implements Chain {
  next(): this;
  value: string; // ERROR
}

declare class NoDefault<T> {
  value: T;
}
interface MissingTypeArg extends NoDefault {} // ERROR

export {};
