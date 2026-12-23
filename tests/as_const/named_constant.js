// @flow

export const kind = 'a';
export const action = {kind, kinds: [kind, 1], nested: {kind}} as const;

declare function id<T>(x: T): T;

// A generic call doesn't widen the literal types in an annotation.
declare const typed: typeof action;
id(typed).kind as 'a'; // OK
id(typed).kinds as Readonly<['a', 1]>; // OK
id(typed).nested.kind as 'a'; // OK
id(typed).kind as 'b'; // ERROR

declare const cond: boolean;
const either = cond ? action : {kind: 'b'} as const;
declare const typedEither: typeof either;
id(typedEither).kind as 'a' | 'b'; // OK
id(typedEither).kind as 'a'; // ERROR
