/* @flow */
// `Iterator` is an `IteratorConstructor`, which extends the abstract class `Iterator`.
class Counter extends Iterator<number> {
  next(): IteratorResult<number, undefined> {
    return {done: true, value: undefined};
  }
}
new Counter().next() as IteratorResult<number, undefined>; // OK
new Counter().next() as IteratorResult<string, undefined>; // ERROR

// The class `Iterator` has the members of `IteratorObject`.
new Counter().map(x => x + 1).toArray() as Array<number>; // OK
new Counter().toArray() as Array<string>; // ERROR

new Iterator<number>(); // ERROR: abstract

Iterator.prototype as Iterator<unknown, unknown, unknown>; // OK
