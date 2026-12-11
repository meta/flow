import type {CycleK} from './cycle_b';

export type CycleCfg = {
  foo: string,
  [key: CycleK]: number,
};
