import React, {useDebugValue} from 'react';

const voidValue = React.useDebugValue(123);

voidValue as void; // Ok
voidValue as string; // Error: void is incompatible with string

React.useDebugValue(123, (x: number) => String(x)); // Ok
useDebugValue('hi', x => x.toUpperCase()); // Ok
React.useDebugValue(123, (x: string) => x); // Error: number is incompatible with string
