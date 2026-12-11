/* This is a regression test. When the config passed to createElement and the
 * component's defaultProps both define a given property, we check whether the
 * config value is empty to replace void-typed config values with the default
 * value. This check used to unwrap opaque types with a declared supertype,
 * which would cause an error. Instead, we need to preserve the unwrapped
 * opaque type.
 */

const React = require("react");

declare opaque type T: string;
declare const x: T;

type Props = { foo: T, ... }

class C extends React.Component<Props, void> {
  static defaultProps: {foo: T, ...} = { foo: x };
}

(<C foo={x} />); // OK

declare opaque type U: void;
declare const u: U;

(<C foo={u} />); // OK: `u` is undefined, so `foo` is the default
