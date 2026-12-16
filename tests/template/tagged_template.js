{
  // list of args
  declare const tag: (quasis: TemplateStringsArray, x: number, y: number) => string;
  tag`foo${1}bar${2}`; // OK
  tag`foo${'bad'}bar${2}`; // ERROR: string !~> number
}

{
  // wrong arity
  declare const tag: (quasis: TemplateStringsArray, number: number) => string;
  tag`foo${1}bar${2}`; // ERROR: expected 2 args, got 3
}

{
  // rest expr
  declare const tag: (quasis: TemplateStringsArray, ...exprs: Array<number>) => string;
  tag`foo${1}`; // OK
  tag`foo${'bad'}`; // ERROR: string !~> number
}

{
  // generic rest param
  declare const quasis: TemplateStringsArray;
  declare const tag: <T = {}>(quasis: TemplateStringsArray, ...exprs: Array<T>) => Array<T>;
  tag`foo` as Array<{}>; // OK
  tag(quasis) as Array<{}>; // OK
  tag`foo${1}` as Array<number>; // OK
}

{
  // raw property
  const tag = (quasis: TemplateStringsArray, x: number) => {
    quasis.raw as ReadonlyArray<string>; // OK
    quasis.raw as empty; // ERROR
  };
  tag`foo${1}`; // OK
}

{
  // `String.raw`
  const x = String.raw`foo${1}bar`;
  x as string; // OK
  x as empty; // ERROR

  String.raw('foo'); // ERROR
}

{
  // `String.raw` with object
  const x = String.raw({
    raw: ['test']
  });
  x as string; // OK
  x as empty; // ERROR
}
