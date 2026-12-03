// An inline interface, such as the one a constructor type stands for, is structural: two
// applications of an alias of one, compared by their expansions, are compared by their members.
import type {ExportedCtor} from './inline_interface_identity_lib';

class Foo {
  foo: string = '';
}
class Bar {
  bar: number = 0;
}

type Ctor<T, Args = void> = new () => T;
declare const ctor: Ctor<Foo>;
ctor as Ctor<Bar, void>; // ERROR
ctor as Ctor<Foo, void>; // OK

declare const exportedCtor: ExportedCtor<Foo>;
exportedCtor as ExportedCtor<Bar, void>; // ERROR
exportedCtor as ExportedCtor<Foo, void>; // OK

type Inline<T, U = void> = interface {x: T};
declare const inline: Inline<string>;
inline as Inline<number, void>; // ERROR
inline as Inline<string, void>; // OK
inline as interface {x: string}; // OK
