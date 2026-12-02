type A = {
  readonly r: number,
  writeonly w: number,
  n: number,
};

{
  declare const x: Partial<A>;

  x.r as number | void; // OK
  x.r = 1; // ERROR

  x.w as number | void; // ERROR
  x.w = 1; // OK

  x.n as number | void; // OK
  x.n = 1; // OK
}

type D = {readonly [key: string]: number};
type W = {writeonly [key: string]: number};

{
  declare const x: Partial<D & D>;
  declare const y: Partial<W & W>;
  declare const z: Partial<A & A>;

  x.k = 1; // ERROR
  y.k = 1; // OK
  z.w = 1; // OK
}
