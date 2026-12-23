// `as` expression allowed
{
  const x = 1;
  x as number; // OK
}
{
  const x = true;
  x as any as number; // OK
}
{
  const x = 1;
  x as boolean; // ERROR
}

// Synthesizable
{
  const obj = {
    prop: [] as Array<number>, // OK
  };
};

// Extends
class A extends (Object as any) { // OK
}
