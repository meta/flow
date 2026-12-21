// @flow
import { greet, version, helper } from 'my-lib';
import type { Config } from 'my-lib';
import { compute, jsxFn, tsFn, tsxFn, mtsFn, ctsFn } from 'my-lib-js';
import { value } from 'my-lib-shadow';
import { foo } from 'pkg-with-types';
import { bar } from 'pkg-with-typings';
import { baz } from 'pkg-with-exports-types';
import { qux } from 'pkg-with-exports-and-types';
import { val } from 'pkg-with-types-extensionless';
import { nested } from 'pkg-with-nested-export-types';
import { mtsVal } from 'pkg-with-nested-export-types-mts';
import { ctsVal } from 'pkg-with-nested-export-types-cts';
import { exportNoTypesCond } from 'pkg-exports-no-types-cond';
import { mainDts } from 'pkg-main-dts-counterpart';
import { exportMjsDts } from 'pkg-exports-mjs-dts';
import { widget } from 'pkg-with-ignored-export-types/widget';
import { nestedFallback } from 'pkg-with-ignored-export-types/nested';
import { nestedTypesFallback } from 'pkg-with-ignored-export-types/nested-types';
import { wildItem } from 'pkg-with-ignored-export-types/wild/item';

// Extensionless and directory imports resolve
greet("world") as string; // OK
greet(42) as string; // ERROR — number not string
helper(1) as string; // OK
version as number; // OK

// .js / .jsx / .ts / .tsx / .mts / .cts → .d.ts / .d.mts / .d.cts mapping resolves
compute(1) as number; // OK
compute("x") as number; // ERROR — string not number
jsxFn(1) as number; // OK
jsxFn("x") as number; // ERROR — string not number
tsFn(1) as number; // OK
tsFn("x") as number; // ERROR — string not number
tsxFn(1) as number; // OK
tsxFn("x") as number; // ERROR — string not number
mtsFn(1) as number; // OK
mtsFn("x") as number; // ERROR — string not number
ctsFn(1) as number; // OK
ctsFn("x") as number; // ERROR — string not number

// Shadowing: .d.ts types win over .js
value as number; // OK
value as string; // ERROR — number not string (d.ts says number)

// Type import works
declare const cfg: Config; // OK
cfg.debug as boolean; // OK

// package.json "types" field: resolves to types.d.ts, not index.js
foo as number;
foo as string; // ERROR — number not string (types.d.ts says number)

// package.json "typings" field (legacy): resolves to types.d.ts
bar as number;
bar as string; // ERROR — number not string (types.d.ts says number)

// package.json "exports" with "types" condition: resolves to types.d.ts
baz as number;
baz as string; // ERROR — number not string (types.d.ts says number)

// package.json with both "exports" and "types": exports wins, "types" field ignored
qux as number;
qux as string; // ERROR — number not string (exports types.d.ts says number)

// package.json "types" field with extensionless target: resolves to .d.ts, not .js
val as number;
val as string; // ERROR — number not string (index.d.ts says number)

// package.json "exports" with "types" nested inside "import": resolves to types.d.ts
nested as number;
nested as string; // ERROR — number not string (types.d.ts says number)

// package.json "exports" with "types" nested inside "import", .d.mts extension
mtsVal as number;
mtsVal as string; // ERROR — number not string (types.d.mts says number)

// package.json "exports" with "types" nested inside "import", .d.cts extension
ctsVal as number;
ctsVal as string; // ERROR — number not string (types.d.cts says number)

// package.json "exports" without "types" condition: .d.ts counterpart of .js resolves
exportNoTypesCond as number;
exportNoTypesCond as string; // ERROR — number not string (index.d.ts says number)

// package.json "main" pointing to .js: .d.ts counterpart resolves
mainDts as number;
mainDts as string; // ERROR — number not string (index.d.ts says number)

// package.json "exports" pointing to .mjs: .d.mts counterpart resolves
exportMjsDts as number;
exportMjsDts as string; // ERROR — number not string (index.d.mts says number)

// package.json "exports" with ignored "types" target falls back to "default" (.js.flow)
widget as number;
widget as string; // ERROR — number not string (widget.js.flow says number)

nestedFallback as number;
nestedFallback as string; // ERROR — number not string (nested.js.flow says number)

nestedTypesFallback as number;
nestedTypesFallback as string; // ERROR — number not string (nested_types.js.flow says number)

wildItem as number;
wildItem as string; // ERROR — number not string (item.js.flow says number)
