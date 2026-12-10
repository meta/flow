// @flow

const cjs = require('./cjs_provider');

const foo1: number | string = cjs.foo; // OK
const foo2: number = cjs.foo; // ERROR

const bar1: string = cjs.bar(1); // OK
cjs.bar('bad'); // ERROR
