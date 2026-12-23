// @flow

// The last value assigned to a variable or property doesn't fix its type.
declare function id<T>(x: T): T;

let page = 1;
page = 2;
const frozen = Object.freeze({page});
let frozenPage = frozen.page;
frozenPage++; // OK
let constPage = id({page} as const).page;
constPage++; // OK
let [first] = id([page] as const);
first++; // OK

const state = {count: 5};
state.count = 0;
let count = id({count: state.count} as const).count;
count++; // OK

// A literal from a union does.
let mode: 'a' | 'b' = 'a';
mode = 'b';
({mode}) as const as {readonly mode: 'a' | 'b'}; // OK
