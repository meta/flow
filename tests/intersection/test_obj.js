/**
 * Tests for intersections of object types
 *
 * @flow
 */

// TODO we should give explicit errors for incompatibilities
// which make an intersection uninhabitable:
// - shared mutable properties with different types
// - different dictionary types
//
// Currently we give no such errors. Instead, we rely on
// the impossibility of providing a value for such a type
// to produce errors on value inflows. This is clearly
// suboptimal, since eg declared vars require no explicit
// provision of values. This leaves the impossible types
// free to flow downstream and satisfy impossible constraints.

// intersection of object types satisfies union of properties
declare const a: A;
var b: B = a;

// intersection of dictionary types:
declare const c: C;
var d: D = c; // ok

// dict type mismatch
type E = { [key: string]: string };
var e: E = c; // error

// A member that an element cannot be read from adds nothing to the element
class Num { a: number }
class Str { b: string }
class Bool { a: boolean }
declare const firstFails: (Num | Str) & Bool;
firstFails['a'] as boolean; // ok
declare const strFirst: (Str | Num) & Bool;
strFirst['a'] = 'x'; // error, `a` is missing in `Str` as for `strFirst.a = 'x'`
