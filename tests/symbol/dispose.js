declare const foo: {
  [Symbol.dispose]: void,
  [Symbol.asyncDispose]: Promise<void>,
};

foo[Symbol.dispose] as void; // OK
foo[Symbol.asyncDispose] as Promise<void>; // OK
