/* @flow */
declare const iterator: IteratorObject<number>;
declare const predicate: (value: number) => boolean;

// Basic usage
iterator.find(predicate) as ?number; // OK

// Propagates type guards
declare const mixedIterator: IteratorObject<number | string>;
declare function guarded(x: number | string): x is number;
mixedIterator.find(guarded) as ?number; // OK
mixedIterator.find(x => typeof x === 'number') as ?number; // OK: inferred two-sided guard

// As in TypeScript, `find` takes `value is S`, so a one-sided guard does not narrow
declare function oneSided(x: number | string): implies x is number;
mixedIterator.find(oneSided) as ?number; // ERROR
