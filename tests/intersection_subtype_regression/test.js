type NonSemanticColor =
  | 'gray'
  | 'blue';

type IconColor =
  | 'active'
  | 'button'
  | NonSemanticColor;

type MediaColor = 'default' | NonSemanticColor;

{
  declare const x: IconColor & MediaColor;
  x as MediaColor; // OK: (IconColor & MediaColor) <: MediaColor
}
{
  declare const x: IconColor & MediaColor;
  x as IconColor; // OK: (IconColor & MediaColor) <: IconColor
}
{
  declare const x: IconColor & MediaColor;
  x as MediaColor; // OK
  x as IconColor;  // OK
}
function typeParamBoundedByIntersection<T extends IconColor & {...}>(x: T): IconColor {
  return x; // OK: T <: (IconColor & {...}) <: IconColor
}
function typeParamBoundedByIntersectionInUnion<T extends {a: 1, ...} & {b: 2, ...}>(x: T): T | null {
  return x; // OK
}

// An intersection whose member is a subtype of a union as a whole (including inline objects with
// distinct property maps, strict supertype unions, and a conditional type's narrowed type param).
{
  declare const x: ({a: number, ...} | {b: string, ...}) & {c: boolean, ...};
  x as {a: number, ...} | {b: string, ...}; // OK
  x as {a: number, ...} | {b: string, ...} | {d: boolean, ...}; // OK
  x as {a: number, ...} | {b: number, ...}; // ERROR
  x as {a: number, ...} | {d: boolean, ...}; // ERROR
}
{
  type A = {kind: 'a', x: number, ...};
  type B = {kind: 'b', y: string, ...};
  type C = {kind: 'c', z: boolean, ...};
  type AB = A | B;
  type Gen<S extends AB> = (s: S) => void;
  type Narrowed<S extends AB> = S extends A | B | C ? Gen<S> : empty; // OK
  type BadNarrowed<S extends A | B | C> = S extends A | B | C ? Gen<S> : empty; // ERROR
}
