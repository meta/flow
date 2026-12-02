// @flow

// A method parameter's type mentions the class's type parameter.
export class C<T> {
  m(x: T, y: typeof x): void {}
}
declare const c: C<number>;
c.m(1, 2); // ok
c.m(1, 'a'); // error

// Labels of function types whose types mention a mapped type's key or `this`.
type Message<T> = {type: T};
export type Handlers<K extends string> = {[T in K]?: (message: Message<T>) => boolean};
declare export class Record<T> {
  // $FlowFixMe[incompatible-variance]
  withMutations: (v: (v: this & T) => unknown) => this & T;
}

// A label is only a value: a name in type position does not find it.
declare export function v(Data: string): Data; // error
type Shadowed = string;
declare export function w(Shadowed: number, y: Shadowed): Shadowed;
w(1, 2); // error

// Labels before `infer` types in the `extends` type of a conditional type.
export type Rest<F> = F extends (v: string, ...rest: infer A) => infer R ? (...rest: A) => R : empty;
