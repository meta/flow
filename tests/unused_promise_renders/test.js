import * as React from 'react';

declare const UntypedComponent: any;
declare function node(): React.Node;
declare function passthrough<T extends React.Node>(value: T): renders T;

<UntypedComponent />; // ok: the render payload is any, not a promise
const element = <UntypedComponent />;
element; // ok
node(); // error: a React.Node may be a promise
passthrough<Promise<null>>(Promise.resolve(null)); // error: the render payload is a promise
