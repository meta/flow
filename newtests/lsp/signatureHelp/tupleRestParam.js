// @flow

declare function namedRest(...params: [string, number]): void;

namedRest(
  /* here */
);

declare function labeledTupleNamedRest(...params: [foo: string, bar: number]): void;

labeledTupleNamedRest(
  /* here */
);

declare function mixedTupleNamedRest(...params: [foo: string, number]): void;

mixedTupleNamedRest(
  /* here */
);
