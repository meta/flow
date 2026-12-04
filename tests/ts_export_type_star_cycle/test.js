// Type-only exports stay available through cyclic imports and barrel re-exports.
import type { L } from './alias_b';
import type { L as ReexportedL } from './alias_a';
import type { LocaleOptions, Helper } from './interface_a';
import type { LocaleOptions as ReexportedOptions } from './barrel';
// Values are re-exported for types only: a value import is an error, and `import type` binds
// them as it does from `./interface_b`.
import { Helper as HelperValue } from './interface_a'; // ERROR
import { fn as fnValue } from './interface_a'; // ERROR
import type { fn } from './interface_a'; // OK

// An alias imported directly from the cycle retains its numeric type.
declare const alias: L;
alias as number; // OK
alias as string; // ERROR

// The same alias retains its numeric type through the type star re-export.
declare const reexportedAlias: ReexportedL;
reexportedAlias as number; // OK
reexportedAlias as string; // ERROR

// An interface extending a type from the cycle retains its inherited property.
declare const options: LocaleOptions;
options.weekStartsOn as number; // OK
options.weekStartsOn as string; // ERROR

// The inherited property also stays precise through an additional barrel export.
declare const reexportedOptions: ReexportedOptions;
reexportedOptions.weekStartsOn as number; // OK
reexportedOptions.weekStartsOn as string; // ERROR

// A class forwarded as a type retains the types of its instance properties.
declare const helper: Helper;
helper.value as number; // OK
helper.value as string; // ERROR

// A function forwarded for types keeps its type under `typeof`.
declare const f: typeof fn;
f() as number; // OK
f() as string; // ERROR

// A TypeScript re-export of such a function re-exports it for type-only use too.
import type {fn as fnFrom} from './reexport_from';
import type {fn as fnRef} from './reexport_ref';
declare const g: typeof fnFrom;
g() as number; // OK
declare const h: typeof fnRef;
h() as number; // OK
import {fn as fnFromValue} from './reexport_from'; // ERROR

// A value and a type of the same name keep both meanings through `export type *`: `typeof` and
// `import typeof` read the value, type positions the type alias.
import type * as ModeNS from './mode_shim';
import type {Mode} from './mode_shim';
import typeof {Mode as ModeT} from './mode_shim'; // OK
declare const m1: typeof ModeNS.Mode;
m1.A as 'a'; // OK
m1.A as 'b'; // ERROR
declare const m2: typeof Mode;
m2.B as 'b'; // OK
declare const m3: ModeT;
m3.A as 'a'; // OK
'a' as Mode; // OK
'c' as Mode; // ERROR
'c' as ModeNS.Mode; // ERROR

// The same through exported annotations.
import {m1 as em1, m2 as em2, m3 as em3, t as et} from './mode_exports';
em1.A as 'a'; // OK
em1.A as 'b'; // ERROR
em2.B as 'b'; // OK
em3.A as 'a'; // OK
et as 'a' | 'b'; // OK
et as 'a'; // ERROR

// A TypeScript re-export of the name keeps the type.
import type {Mode as ReexportedMode} from './mode_reexport';
'a' as ReexportedMode; // OK
'c' as ReexportedMode; // ERROR

// A type the module exports itself hides the re-exported value of the same name.
import type {Mode as OwnMode} from './mode_own_type';
1 as OwnMode; // OK
declare const own: typeof OwnMode; // ERROR
