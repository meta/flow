// @flow

// The literal last assigned to a variable or property is not its type.
declare function id<T>(x: T): T;

let page = 1;
page = 2;
const current = page;
const frozen = Object.freeze({page, current, either: page || 3});
let frozenPage = frozen.page;
frozenPage++; // OK
let frozenCurrent = frozen.current;
frozenCurrent++; // OK
let frozenEither = frozen.either;
frozenEither++; // OK
let constPage = id({page} as const).page;
constPage++; // OK
let [first] = id([page] as const);
first++; // OK
let spreadPage = id({...{page}} as const).page;
spreadPage++; // OK

let state = {count: 5};
state.count = 0;
let count = id({count: state.count} as const).count;
count++; // OK
state = {count: 1};
let newCount = id({count: state.count} as const).count;
newCount++; // OK

// A literal from a union does.
let mode: 'a' | 'b' = 'a';
mode = 'b';
({mode}) as const as {readonly mode: 'a' | 'b'}; // OK
