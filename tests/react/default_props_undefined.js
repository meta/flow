import React from 'react';

class Foo extends React.Component<{bar: number, ...}, void> {
  static defaultProps: {bar: number, ...} = {bar: 42};
}

<Foo bar={42}/>; // OK
<Foo bar="42"/>; // Error
<Foo bar={undefined}/>; // OK: React will replace `undefined` with the default.

class Bar extends React.Component<{baz: number, ...}, void> {
  static defaultProps: {baz: string, ...} = {baz: '42'};
}

function f<T>(x: T extends string ? empty : number) {
  <Bar baz={x} />; // Error: where `x` is empty, React uses the default, a string
}

type N = (x: number) => number;
type S = (x: string) => string;
declare const ns: N & S;
declare const sn: S & N;
declare class WithDefault extends React.Component<{f: S}> {
  static defaultProps: {f: S};
}

<WithDefault f={ns} />; // OK: the second overload matches
<WithDefault f={sn} />; // OK

const onlyUndefined: undefined & undefined = undefined;
<Bar baz={onlyUndefined} />; // Error: React uses the string default
function withEmptyBranch<T>(x: T extends string ? (number & empty) : number) {
  <Bar baz={x} />; // Error: the empty branch takes the string default
}

declare opaque type Missing: undefined;
declare opaque type Wrapped: Missing | number;
declare const wrapped: Wrapped;
<Bar baz={wrapped} />; // Error: `Missing` takes the string default

type RecSame<T> = T extends string ? RecSame<T> | RecSame<T> : number;
function withRecSame<T>(x: RecSame<T>) {
  <Foo bar={x} />; // OK
}

type RecBranch<T> = T extends string ? RecBranch<T | null> | RecBranch<T | boolean> : number;
function withRecBranch<T>(x: RecBranch<T>) {
  <Foo bar={x} />; // OK
}

opaque type LocalNonVoid: ?number = number;
declare const localNonVoid: LocalNonVoid;
<Bar baz={localNonVoid} />; // OK: local opaque's underlying type is non-void
