import * as React from 'react';

// Instantiation repositions what an application of an alias stands for at the application, so the
// element of a component that a conditional type gives renders it where it is created.
component Tile() {
  return null;
}
component Other() {
  return null;
}
type Unwrap<T> = T extends {m: infer M} ? M : null;
declare function unwrap<T>(x: T): Unwrap<T>;
const Unwrapped = unwrap({m: Other});
component Group(children: renders* Tile) {
  return null;
}
<Group>
  {/* $FlowExpectedError[incompatible-type] */}
  <Unwrapped />
</Group>;

// So does it with each member of a union that a distributive conditional type gives.
component Another() {
  return null;
}
declare const box: {m: typeof Other} | {m: typeof Another};
const UnwrappedEither = unwrap(box);
<Group>
  {/* $FlowExpectedError[incompatible-type] */}
  <UnwrappedEither />
</Group>;
