import * as React from 'react';

// The default props of a class component may be those of its superclass: subtyping looks up in its
// prototype the static property that the class does not have.
type BaseProps = Readonly<{
  children: React.Node,
  fallback?: null | (() => React.Node),
  resetCount?: number,
}>;
class Base<TProps extends BaseProps = BaseProps> extends React.PureComponent<TProps, {}> {
  static defaultProps: Readonly<{resetCount: number}> = {resetCount: 0};
}
type Props<TC extends React.Node, TF extends React.Node> = Readonly<{
  ...BaseProps,
  children: TC,
  fallback: () => TF,
}>;
class Impl<TC extends React.Node, TF extends React.Node> extends Base<Props<TC, TF>> {
  render(): TC | TF {
    return this.props.children;
  }
}
const Typed = Impl as component< // ok
  TC extends React.Node = React.Node,
  TF extends React.Node = React.Node,
>(...Props<TC, TF>) renders (TC | TF);
