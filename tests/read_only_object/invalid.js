{
  declare const x: Readonly<string>; // OK, as in TypeScript: Readonly of a primitive is the primitive
}
{
  declare const x: Readonly<boolean>; // OK, as in TypeScript: Readonly of a primitive is the primitive
}
{
  declare const x: Readonly<() => void>; // ERROR
}
{
  type Primitive = number | string;
  declare const x: Readonly<Primitive>; // OK, as in TypeScript: Readonly of a primitive is the primitive
}
{
  declare const x: Partial<number>; // OK, as in TypeScript: Partial of a primitive is the primitive
  declare const y: Required<number>; // OK, as in TypeScript: Required of a primitive is the primitive
}
