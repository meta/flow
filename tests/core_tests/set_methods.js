// @flow

declare const numSet: Set<number>;
declare const roNumSet: ReadonlySet<number>;
declare const strSet: Set<string>;
declare const numMap: Map<number, string>;
declare const roNumMap: ReadonlyMap<number, string>;
declare const customSetLike: {
  readonly size: number,
  has(value: number): boolean,
  keys(): Iterator<number>,
};

// isSubsetOf / isSupersetOf / isDisjointFrom take ReadonlySetLike<unknown>
numSet.isSubsetOf(numSet) as boolean; // ok
numSet.isSubsetOf(roNumSet) as boolean; // ok
numSet.isSubsetOf(strSet) as boolean; // ok
numSet.isSubsetOf(numMap) as boolean; // ok
numSet.isSubsetOf(roNumMap) as boolean; // ok
numSet.isSubsetOf(customSetLike) as boolean; // ok
roNumSet.isSupersetOf(numSet) as boolean; // ok
roNumSet.isDisjointFrom(strSet) as boolean; // ok

// Set remains invariant despite merging with lib.esnext.collection.d.ts
numSet as Set<number | string>; // error

// intersection returns Set<T & U>
declare const unionSet: Set<number | string>;
const inter = unionSet.intersection(numSet);
inter as Set<(number | string) & number>; // ok
inter as Set<string>; // error
