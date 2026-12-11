// @flow

// In a tuple type written in Flow, only the last spread can have an unknown number of elements.
import type { Lead } from './non_last_rest';

type Concat<A extends ReadonlyArray<unknown>, B extends ReadonlyArray<unknown>> = [...A, ...B]; // ERROR
declare const arrays: Concat<Array<string>, ReadonlyArray<number>>;
arrays as empty; // OK: the tuple type is `any`

type LeadingFlow = [...Array<string>, boolean]; // ERROR
declare const leadingFlow: LeadingFlow;
leadingFlow as empty; // OK: the tuple type is `any`

type MiddleFlow = [number, ...Array<string>, boolean]; // ERROR
declare const middleFlow: MiddleFlow;
middleFlow as empty; // OK: the tuple type is `any`

// Spreading imported TS leading-rest tuples in Flow collapses multiple rests cleanly
// and reports errors anchored in the current file.
type DoubleLead = [...Lead, ...Lead];
const dlOk: DoubleLead = ['a', 1, 'b', 2]; // OK
const dlBad: DoubleLead = [true]; // ERROR
type SpreadAfterInexact = [...[boolean, ...], ...Lead]; // ERROR

// Non-last array spreads remain synthesizable for reduce callbacks and ternary ValueHints.
{
  declare const entries: Array<[string, Array<number>]>;
  const groups: Array<{name: string, params: Array<number>}> = entries.reduce(
    (acc, [group, params]) => [...acc, {name: group, params}],
    [],
  );

  declare const nodes: Array<{id: number}>;
  declare const updated: {id: number};
  declare const cond: boolean;
  const reduced = cond
    ? nodes.reduce((memo, node) => {
        if (node.id === 0) {
          return [...memo, updated];
        }
        return [...memo, node];
      }, [])
    : [...nodes, updated];

  declare const runs: Array<number>;
  declare const cond2: boolean;
  declare const cond3: boolean;
  const obj = {
    runs: cond
      ? []
      : cond2
        ? [runs[0], runs[1]]
        : cond3
          ? [...runs, runs[0]]
          : runs,
  };

  declare const dbInit: Array<() => void>;
  declare const addInit: () => void;
  const cfg = {
    postInit: cond ? [] : [() => {}, ...dbInit, addInit],
  };

  declare const values: Array<'HIVE' | 'PRESTO'>;
  const filtered = cond
    ? values.filter(v => v !== 'HIVE')
    : [...values, 'HIVE', 'PRESTO'];
}
