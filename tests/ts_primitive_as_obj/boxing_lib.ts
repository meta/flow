/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export interface HasLength {
  length: number;
}

function notString(x: string & HasLength): false {
  return !x; // ERROR: the empty string also satisfies HasLength
}
notString('');

function lengthOrSelf(x: HasLength): number {
  if (!x) return x; // ERROR: this branch is reachable for the empty string
  return x.length;
}
lengthOrSelf('');

interface Readable { read(): string; }
interface SizedReadable extends HasLength, Readable {}
function knownObject(x: SizedReadable): string {
  return x && x.read(); // OK: no falsy primitive provides read
}
function knownObjectLiteral(x: {p: number}): false {
  return !x; // OK
}
function knownConstructor(x: {new(): Readable}): Readable {
  return x && new x(); // OK: a construct signature also excludes primitives
}
function knownCallable(x: {(): string}): string {
  return x && x(); // OK
}
