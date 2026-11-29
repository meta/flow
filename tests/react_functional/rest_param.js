import * as React from "react";

// A rest param receives the props as its first element
declare const Rest: (...args: ReadonlyArray<unknown>) => null;
Rest as React.FC<{ children: React.Node }>; // ok
<Rest foo="" />; // ok

declare const PropsAndRest: (
  props: { foo: string },
  ...rest: ReadonlyArray<unknown>
) => null;
PropsAndRest as React.ComponentType<{ foo: string }>; // ok
<PropsAndRest foo={0} />; // error: number ~> string

declare const StringRest: (...args: ReadonlyArray<string>) => null;
StringRest as React.ComponentType<{ foo: string }>; // error: props ~> string
