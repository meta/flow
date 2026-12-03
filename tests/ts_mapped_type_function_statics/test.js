import type {Assert, ReadonlyAssert, PartialAssert} from 'assert-like';

declare const picked: Assert;
picked.ok(true);
picked.equal(1, 1);
declare const readonlyAssert: ReadonlyAssert;
readonlyAssert.strict as boolean;
declare const partialAssert: PartialAssert;
partialAssert.strict as boolean | void;

picked.strict; // ERROR
readonlyAssert.strict as string; // ERROR
partialAssert.strict as boolean; // ERROR
