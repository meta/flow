// @flow

// A value in an `as const` object keeps its literal type, like a literal written there, also when
// the object is passed to a generic function.
declare function id<T>(x: T): T;

export const kind = 'a';
export const symbol = Symbol();
export const action = {kind, kinds: [kind, 1], nested: {kind}, symbol} as const;

id(action).kind as 'a'; // OK
id(action).kinds as Readonly<['a', 1]>; // OK
id(action).nested.kind as 'a'; // OK
id(action).symbol as typeof symbol; // OK
id(action).kind as 'b'; // ERROR

const computed = {['key']: kind, single: kind as const} as const;
id(computed).key as 'a'; // OK
id(computed).single as 'a'; // OK
id({kind: kind as const}).kind as 'a'; // OK

id(Object.freeze({kind})).kind as 'a'; // OK

// Without `as const`, it is widened.
id({kind}).kind as 'a'; // ERROR
