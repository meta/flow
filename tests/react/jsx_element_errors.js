import * as React from 'react';

function MyComp() {
  return null;
}

declare component Foo();

// JSX spread error preserves element name
<MyComp {...123} />; // ERROR

// Upper bound `{...}` still allows object/interface/unknown/keyof targets
(<div /> as {...}); // OK
(<div /> as Object); // OK
(<div /> as interface {}); // OK
(<div /> as unknown); // OK
(<div /> as keyof any); // OK
(<div /> as keyof {[key: unknown]: number}); // OK

// Narrowed React.MixedElement preserves its narrowed upper bound
declare opaque type Brand: {...};
declare function isBrand(x: unknown): x is Brand;
declare const el: React.MixedElement;
if (isBrand(el)) {
  (el as Brand); // OK
}

// Bounded opaque with `{...}` upper bound still succeeds through target's `lower_t`
declare opaque type O<T> super {...} extends {...};
declare opaque type P super O<number>;
declare const oStr: O<string>;
(oStr as P); // OK

// Non-object targets (including type parameters) render React element
(<div /> as number); // ERROR
(<MyComp /> as empty); // ERROR
function returnGeneric<T>(): T {
  return <div />; // ERROR
}

// Indexer value mismatch on inexact upper bound keeps UnknownUnspecifiedProperty
(<div /> as {[key: string]: number}); // ERROR

// MixedElement renders error reports React element
(<div /> as renders 'svg'); // ERROR

// Specific ExactReactElement_DEPRECATED variants are not collapsed to React element
declare const strElem: ExactReactElement_DEPRECATED<string, unknown>;
(strElem as renders 'svg'); // ERROR

declare const restrictedElem: ExactReactElement_DEPRECATED<
  string | component(...empty) renders Foo,
  unknown,
>;
(restrictedElem as renders 'svg'); // ERROR
