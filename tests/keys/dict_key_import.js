import type {DictKey} from './dict_key_export';

const o = {a: 1};
declare const k1: DictKey;
declare const k2: DictKey;
o[k1]; // error at k1, not at the indexer key in dict_key_export.js
o[k2]; // error at k2

import type {NestedKeyB, NestedKeyOuter} from './dict_key_export';
import {
  nestedDict,
  propOfUnionVoid,
  propOfVoidKey,
  spreadUnionVoidKey,
  spreadVoidKey,
} from './dict_key_export';

// Nested enum alias unions optimized before Object.keys must not widen alias members to string.
export function nested_enum_object_keys(
  x: NestedKeyOuter,
  y: NestedKeyB,
): Array<NestedKeyOuter> {
  const _1: 'a' | 'b' | 'c' | 'z' = y;
  const _2: 'a' | 'b' | 'c' | 'd' | 'e' | 'z' = x;
  return Object.keys(nestedDict); // okay
}

spreadVoidKey.x as number; // ok
spreadVoidKey.y as number; // ok
spreadVoidKey.nonexistent; // error: must not have `[any]` indexer
propOfVoidKey as empty; // ok

spreadUnionVoidKey.x as number; // ok
spreadUnionVoidKey.a; // error: `keyof (void | {a: number})` is `empty`, not `'a'`
propOfUnionVoid as empty; // ok
