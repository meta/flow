import * as React from 'react';

// An application of `any`, as of a name that does not resolve, is `any`, so an element of a
// component of that type renders `any`.
// $FlowFixMe[cannot-resolve-name]
declare const C: Unresolved<string>;
component Takes(description?: ?string) {
  return null;
}
<Takes description={<C />} />; // ok
