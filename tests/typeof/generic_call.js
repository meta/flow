// @flow

declare function id<T>(x: T): T;
declare function orNull<T>(x: T | null): T;

const defaults = {page: 1} satisfies {page: number};
declare const named: typeof defaults;
declare const written: {page: 1};

// A generic call widens the literal types in the type of a value.
id(defaults).page = 2; // OK
orNull(defaults).page = 2; // OK

// It doesn't widen them in an annotation, whether it names a value or not.
id(named).page = 2; // ERROR
id(written).page = 2; // ERROR
orNull(named).page = 2; // ERROR
orNull(written).page = 2; // ERROR

declare const maybeNamed: ?typeof defaults;
declare const maybeWritten: ?{page: 1};
id(maybeNamed ?? defaults).page = 2; // ERROR
id(maybeWritten ?? defaults).page = 2; // ERROR
