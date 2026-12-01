// `unknown`, and an opaque type bounded by it, flow to a maybe type without null and void, as
// subtyping narrows them: `T` is `unknown` without null and void, or the opaque type with that bound.
import type {N} from './mixed_maybe_def';
declare function maybe<T>(x: ?T): T;

declare const m: unknown;
let s = maybe(m);
s = null; // error

declare const n: N;
let r = maybe(n);
r = null; // error
