// @flow

type X = () => number;

declare const x1: ?X;
declare const x2: X;

x1?.() as empty;
x2?.() as empty;

declare const x3: ?() => () => number;
x3?.()();
(x3?.())();

type F = (n: number) => number;
type G = (s: string) => string;
declare const one: (?F) & G;
declare const both: (?F) & (?G);
one?.(1) as number; // lint only
one?.('s') as string; // lint only, even though the first overload failed
both?.('s') as string; // error: possibly undefined

declare const obj: (?{m: F, ...}) & {m: G, ...};
obj?.m('s') as string; // lint only

declare const optional: {m?: F, ...} & {m: G, ...};
optional.m?.('s') as string; // lint only: the optional method failed
