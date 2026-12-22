// @flow

import {makeFoo} from './dep_a';
import type {Bar} from './dep_b';
import {makeBaz} from './dep_b';

declare function useBar(b: Bar): void;
declare function expectStr(x: string): void;
declare function expectNum(x: number): void;

export function testMerge(b: Bar) {
  useBar(b);
  const items = [
    ['first', makeFoo(), makeBaz()],
    ['second', makeFoo(), makeBaz()],
  ];
  for (const [label, foo, baz] of items) {
    expectStr(label);
    expectNum(foo.id);
    expectNum(baz.count);
  }
}
