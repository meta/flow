// @flow

type Foo = {foo: number, ...};

declare const x: Foo;
declare const mixed: unknown;
declare const any: any;
declare const empty: empty;
declare const maybe: ?Foo;
declare const union: Foo | null | void;

x?.foo as ?number; // no error, lint
mixed?.foo as ?number; // error, no lint
any?.foo as ?number; // no error, no lint
empty?.foo as ?number; // no error, no lint
maybe?.foo as ?number; // no error, no lint
union?.foo as ?number; // no error, no lint

// The same nullish value must be possible in every member, independently of
// which member supplies the property.
declare const left: (?Foo) & Foo;
declare const right: Foo & (?Foo);
declare const disjoint: (null | Foo) & (void | Foo);
declare const second: (?{bar: string, ...}) & Foo;
left?.foo as number; // lint only
right?.foo as number; // lint only
disjoint?.foo as number; // lint only
second?.foo as number; // lint only

declare const overlap: (void | Foo) & (undefined | Foo);
overlap?.foo as number; // error: possibly undefined

// Null needn't be assignable to a conditional for a particular instantiation to allow it.
type Conditional<T> = T extends string ? null : Foo;
function read<T>(x: (?Foo) & Conditional<T>): number {
  return x?.foo; // error: possibly undefined
}
read<string>(null);
