import * as React from 'react';

// The statics of `Class<C<T>>` are those of `C`, as `GetStaticsT` gives them: the default props of
// a class component.
declare class Wrapped<O> extends React.Component<{...O, mode: string}> {
  static defaultProps: {mode: string};
}
declare function wrap<O>(): Class<Wrapped<O>>;
const W: React.ComponentType<{a: string, mode?: string}> = wrap(); // ok
