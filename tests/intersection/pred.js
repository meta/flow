/**
 * Test interaction of object intersections and predicates.
 * Definitions in lib/lib.js
 *
 * @flow
 */

type DuplexStreamOptions = ReadableStreamOptions & WritableStreamOptions & {
  allowHalfOpen? : boolean,
  readableObjectMode? : boolean,
  writableObjectMode? : boolean
};

function hasObjectMode_bad(options: DuplexStreamOptions): boolean {
  return options.objectMode
    || options.readableObjectMode
    || options.writableObjectMode; // error, undefined ~> boolean
}

function hasObjectMode_ok(options: DuplexStreamOptions): boolean {
  return !!(options.objectMode
    || options.readableObjectMode
    || options.writableObjectMode);
}

declare class HasA { a: number }
declare class HasB { b: string }

function testMissingInAllMembers(
  x: HasA & HasB,
  y: (HasA & HasB) | string,
  z: HasA | string,
): void {
  if (x.c === 0) {} // error: `c` is in no member
  if (!y || y.length === 0) {} // ok, as for `z`
  if (!z || z.length === 0) {}
}

function testFoundInSomeMember<T>(
  x: T & {isActive: boolean, ...},
  f: (() => void) & {extra: number},
): void {
  if (x.isActive) {} // ok: `T` has no properties, so the next member is looked in
  if (f.length) {} // ok: `Function.prototype` has `length`
  if (f.extra) {}
}

function testOptionalChain(
  x: HasA & HasB,
  y: (HasA & HasB) | {markup: string},
  z: ?(HasA & HasB),
): void {
  if (x?.c === 0) {} // error: `c` is in no member
  if (y?.markup == null) {} // ok: `{markup: string}` has `markup`
  if (z?.a) {
    z.a as number; // ok
  }
  if (z?.c === 0) {} // error: `c` is in no member
}
