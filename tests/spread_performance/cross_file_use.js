// @flow
import {u, m, Poly, polyFn} from './cross_file_def';
import type {A, Spread2, PolyDefaultFn} from './cross_file_def';

const v = {
  ...u,
  ...m,
};
declare const t: {
  ...A,
  ...A,
  ...{},
};
const p = Poly<A, A>();
declare const s: Spread2<A, A>;
s as empty;
const fn1: (x: A) => empty = polyFn;
type CondRet = PolyDefaultFn extends (x: any) => infer Ret ? Ret : empty;
declare const cr: CondRet;
cr.p as empty;
