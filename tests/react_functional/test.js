import * as React from "react";

function F(props: { foo: string }) {
  return null;
}
<F />; // error: missing `foo`
<F foo={0} />; // error: number ~> string
<F foo="" />; // ok

// props subtyping is property-wise covariant
function G(props: { foo: string | number }) {
  return null;
}
<G foo="" />; // ok

var Z = 0;
<Z />; // error, expected React component

// Ensure ComponentType type is usable
const H: React.ComponentType<{ foo: string }> = props => {
  return null;
};
<H foo="" />; // ok

// An overloaded component takes the first of its members that fits, instantiated where it is
// polymorphic.
declare const Overloaded: (<T>(props: {foo: T}) => null) & ((props: {bar: string}) => null);
<Overloaded foo={0} />; // ok
<Overloaded bar="" />; // ok
<Overloaded bar={0} />; // error
