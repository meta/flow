// @flow

enum B of boolean {
  A = true,
  B = false,
}

enum N of number {
  A = 1,
  B = 2,
}

enum S of string {
  A,
  B,
}

enum Y of symbol {
  A,
  B,
}

enum B2 of boolean {
  A = true,
  B = false,
}

const s: string = S.A as string; // OK
const b: boolean = B.A as boolean; // OK
const n: number = N.A as number; // OK
const y: symbol = Y.A as symbol; // OK

const X = B; // Renaming
X.A as boolean; // OK

S.A as ?string; // Error: if casting to representation type, must cast to exactly it

const ss: S = S.A as S; // OK
const bb: B = B.A as B; // OK
const nn: N = N.A as N; // OK
const yy: Y = Y.A as Y; // OK

S.A as ?S; // OK
S.A as S | B; // OK
S.A as unknown; // OK

type T = string;
S.A as T; // OK

B.A as number; // Error
S.A as boolean; // Error
N.A as boolean; // Error
Y.A as boolean; // Error
X.A as string; // Error

declare const BB: typeof B | typeof B2;
const bba: B | B2 = BB.A;
BB.A as boolean; // OK

declare const bs: B | B2;
bs as boolean; // OK

declare const BS: typeof B | typeof S;
const bsa: B | S = BS.A;
BS.A as string | boolean; // Error

declare const sb: S | B;
sb as string | boolean; // Error

S.A as interface {}; // Error
S.A as empty; // Error

type I<T> = T;
{
  declare const x: I<S>;
  const s: string = x as string; // OK
}

// EvalT-wrapped enum unions and intersections
{
  type U = NonNullable<?(S | string)>;
  declare const u: U;
  const s1: string = u as string; // OK
  const u1: U = u as U; // OK
  u as ?string; // Error

  declare function nonNull<T>(x: T): NonNullable<T>;
  declare const maybeUnion: ?(S | string);
  const s2: string = nonNull(maybeUnion) as string; // OK

  declare const vals: Values<{a: S, b: string}>;
  const s3: string = vals as string; // OK

  declare const ro: Readonly<{a: S | string}>;
  const s4: string = ro.a as string; // OK

  declare const nested: NonNullable<Values<Readonly<{a: ?S, b: ?string}>>>;
  const s5: string = nested as string; // OK

  declare const bad: NonNullable<?(S | number)>;
  bad as string; // Error on number only

  declare const evalInter: NonNullable<?(S & number)>;
  const s6: string = evalInter as string; // OK

  declare const interEnum: NonNullable<?S> & number;
  const s7: string = interEnum as string; // OK

  function interBadDestructorFirst<T>(x: Values<T> & S): string {
    return x as string; // OK
  }

  function interBadDestructorSecond<T>(x: string & Values<T>): string {
    return x as string; // OK
  }
}
