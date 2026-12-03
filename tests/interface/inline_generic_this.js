// `this` in a generic inline interface is the interface applied to the same type arguments.
import type {ExportedBuilder, ExportedStore} from './inline_generic_this_lib';

type Builder<T> = interface {set(v: T): this, build(): T};
declare const b: Builder<string>;
b.set('x').build() as string; // OK
b.set('x').build() as number; // error: string ~> number
b.set('x') as Builder<string>; // OK
b.set('x').set('y') as Builder<string>; // OK

declare const eb: ExportedBuilder<string>;
eb.set('x').build() as string; // OK
eb.set('x').build() as number; // error: string ~> number

function build<T>(x: Builder<T>, t: T): T {
  return x.set(t).build(); // OK
}

type Node<T> = interface {value: T, clone(): this, equals(other: this): boolean};
declare const n: Node<number>;
n.clone().value as number; // OK
n.equals(n.clone()); // OK

type Store<S> = interface {getState(): S, subscribe(listener: () => void): void};
declare const store: Store<number>;
store.subscribe as (
  this: interface {getState(): number, subscribe(listener: () => void): void},
  listener: () => void,
) => void; // OK
declare const exportedStore: ExportedStore<number>;
exportedStore.subscribe as (
  this: interface {getState(): number, subscribe(listener: () => void): void},
  listener: () => void,
) => void; // OK
