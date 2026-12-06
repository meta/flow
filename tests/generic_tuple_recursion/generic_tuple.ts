// A tuple type written in TypeScript that spreads a type parameter bounded by an array before other
// elements is a generic tuple type, as in TypeScript. Each line has TypeScript's verdict.

type Nums<T extends ReadonlyArray<number>> = T;

type Last<S extends ReadonlyArray<number>> = Nums<[...S]>; // OK
type BeforeElement<S extends ReadonlyArray<number>> = Nums<[...S, number]>; // OK
type BeforeSpread<S extends ReadonlyArray<number>, U extends ReadonlyArray<number>> = Nums<[...S, ...U]>; // OK

// Reduced from `CollectStateConfigs` in Lexical's `LexicalNodeState.d.ts`.
type Collect<Configs> = Configs extends [infer Own, ...infer Parents]
  ? Own extends {configs: infer S}
    ? S extends ReadonlyArray<number>
      ? [...S, ...Collect<Parents>] // OK
      : Collect<Parents>
    : Collect<Parents>
  : [];
type Collected<Configs> = Nums<Collect<Configs>>;

function relate<S extends ReadonlyArray<number>, U extends ReadonlyArray<string>>(
  x: [...S, number],
  y: [...S, 1],
  u: [...U, number],
) {
  const a1: ReadonlyArray<number> = x; // OK
  const a2: Array<number> = x; // OK
  const a3: [...S, number] = y; // OK
  const a4: [...S, string] = x; // ERROR
  const a5: [...S, number] = u; // ERROR
  const a6: S = x; // ERROR
  const a7: [number] = x; // ERROR
  const a8: number = x[0]; // OK
  const a9: string = x[0]; // ERROR
}

function normalize<S extends ReadonlyArray<number>, T extends ReadonlyArray<number>>(
  a: [1, ...[2, 3], ...S, 4],
  b: [...S, ...[...T, 1]],
  c: [...S, ...Array<string>, 1],
) {
  const b1: [1, 2, 3, ...S, 4] = a; // OK
  const b2: [...S, ...T, 1] = b; // OK
  const b3: Array<number | string> = c; // OK
  const b4: Array<number> = c; // ERROR
}

function rests<S extends ReadonlyArray<number>>(
  x: [...S, ...Array<string>],
  y: [...S, 1, 2],
) {
  const c1: [...S, ...Array<string>] = x; // OK
  const c2: [...S, ...Array<number>] = x; // ERROR
  const c3: [...S, ...Array<number>] = y; // OK
  const c4: [...S, ...Array<string>] = y; // ERROR
}

// A variadic element against a rest element is checked against a mutable array.
function variadicRest<U extends Array<unknown>, R extends ReadonlyArray<number>, M extends Array<number>>(
  r: [...U, ...R],
  m: [...U, ...M],
) {
  const d1: [...U, ...Array<number>] = r; // ERROR
  const d2: [...U, ...Array<number>] = m; // OK
}

type Y<S extends ReadonlyArray<number>> = [...S, number];
const y1: Y<[1, 2]> = [1, 2, 3]; // OK
const y2: Y<[]> = [3]; // OK
const y3: Y<[1]> = [1]; // ERROR
