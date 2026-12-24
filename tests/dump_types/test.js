// @flow
var num = require('./import');
function foo(x: number) { }
foo(0);
var a:string = num;

// test deduping of inferred types
function nullToUndefinedWrapper(f: (val: any | any | ?string | ?string) => unknown) {}
nullToUndefinedWrapper((val) => val === null ? undefined : val);
