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
