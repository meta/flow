// Invalid object property shorthand
{
  declare const x: {foo: 1, bar: boolean};

  const out = match (x) {
    {foo, ...} => 0, // ERROR
    {foo, bar: true} => 0, // ERROR
  };
}

// `default` as wildcard
{
  declare const x: unknown;

  match (x) {
    default => {} // ERROR
  }
}
