declare class T {}
declare const x: T;

declare class U {}
declare let y: U;

type O1 = {...{p:T, ...}|{q:U, ...}, ...};
declare const o1: O1;
o1 as {readonly p?:T, ...}|{readonly q?:U, ...}; // ok

type Union1 = {[key: string]: number} | {foo: number}
type Union2 = {bar: number} | {[key: number]: string};

declare const x1: {...Union1, ...Union2, ...}; // Error, indexer on right
x1 as {...};

declare const x5: {...Union1, ...{...}, ...} // OK
x5 as {...};

y = {}; // unsealed

type UnsealedInUnion = Union1 | Union2 | typeof y;
declare const x2: {...UnsealedInUnion, ...}; // Error, unsealed
x2 as {...};

type Union3 = {foo: number} | {bar: number};
type Union4 = {baz: number } | {qux: number};
declare const x3: {...Union3, ...Union4};
(x3 as {foo: number, baz: number} // Should consider erroring instead of calculating combinatorial blowup
   | {foo: number, qux: number}
   | {bar: number, baz: number}
   | {bar: number, qux: number}
);

interface I1 {}
type Union5 = I1 | Union3 | Union4;
declare const x4: {...Union5, ...}; // OK
x4 as {...};

// Indexed access over a union key on a ReactDRO-wrapped Record or Array
// collapses duplicate evaluated EvalTs before object spread (no bogus
// exponential-spread even without reposition_inner).
declare hook useState<S>(init: () => S): [S, (updater: (prev: S) => S) => void];
declare hook useConfig<C>(x: C): C;

type Dim = 'a' | 'b' | 'c' | 'd';
type Strength = 'strong' | 'partial' | 'weak';
type Row = {strength: Strength, reason: string};

component RecordHookSpread(dim: Dim, initial: Readonly<{[K in Dim]: Row}>) {
  const [applicability] = useState<Readonly<{[K in Dim]: Row}>>(() => initial);
  const row = applicability[dim];
  const mergeRow = (patch: Partial<typeof row>) => {
    const merged = {...row, ...patch}; // OK: not exponential-spread
    merged.strength as Strength; // OK
    merged.strength as number; // Error: Strength ~> number
    return merged;
  };
  const cfg = useConfig<{[K in Dim]: {readonly [key: string]: string}}>({
    a: {},
    b: {},
    c: {},
    d: {},
  });
  const base = cfg[dim];
  const mergedDict = {...base, ...cfg[dim]}; // OK: not exponential-spread
  mergedDict as {readonly [key: string]: string}; // OK
  return null;
}

component ArrayHookSpread(
  cond: boolean,
  idx: 0 | 1 | 2 | 3,
  initial: Array<Row>,
  fallback: {extra: number},
) {
  const [arr] = useState<Array<Row>>(() => initial);
  const row = arr[idx];
  const mergeRow = (patch: Partial<typeof row>) => {
    const merged = {...row, ...patch}; // OK: not exponential-spread
    merged.reason as string; // OK
    return merged;
  };
  const nested = cond ? arr[idx] : fallback;
  const mergedNested = {...nested, tag: 'ok'}; // OK: collapsed OpenT inside union
  mergedNested.tag as string; // OK
  return null;
}
