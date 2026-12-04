import type {aType as aType0} from "./forward_only";
"asdf" as aType0; // ok
42 as aType0; // error

import type {nope} from "./forward_only"; // error
import {aNum} from "./forward_only"; // error

import {
  middleString,
} from "./forward_with_exports"; // ok
import type {
  aType,
  middleType,
} from "./forward_with_exports";
import {aNum as ignore} from "./forward_with_exports"; // error

// local exports override remote exports
import type {aType as aType1} from "./local_override1";
42 as aType1; // ok
"asdf" as aType1; // error

// local exports override remote exports regardless of export order
import type {aType as aType2} from "./local_override2";
42 as aType2; // ok
"asdf" as aType2; // error

// a value re-exported for type-only use does not hide a local value export
import type {aNum as aNum3} from "./local_value_override";
declare const v: aNum3;
v.x as number; // ok

// nor a value export of an `export *`, in either order
import type {aNum as aNum4} from "./star_value_override";
declare const w: aNum4;
w.x as number; // ok
import type {aNum as aNum5} from "./star_value_override_reversed";
declare const w2: aNum5;
w2.x as number; // ok

// nor a local value export further down a chain of `export type *`
import type {aNum as aNum6} from "./chain_override";
declare const u: aNum6;
u.x as number; // ok

// `import type` binds a value re-exported for type-only use, as it binds a value export
import type {aNum as aNum7} from "./forward_only";
42 as typeof aNum7; // ok
"asdf" as typeof aNum7; // error
