// 1. Ambient declare module with `export * as` and `export * from`
import fs from 'node:fs';
import {default as fsNamedDef, promises, readFileSync, type Stats} from 'node:fs';
import * as fsStar from 'node:fs';
import type fsType from 'node:fs';
import typeof fsTypeof from 'node:fs';
const fsReq = require('node:fs');

import fs2 from 'fs';
import {promises as p2, readFileSync as rfs2, type Stats as Stats2} from 'fs';
import * as fs2Star from 'fs';
const fs2Req = require('fs');

import pathStar from 'path-star';
import {join, type ParsedPath} from 'path-star';

fs.readFileSync('a') as string;
fs.promises.readFile('a') as Promise<string>;
({size: 1}) as fs.Stats;
({fd: 1}) as fs.promises.FileHandle;
fsNamedDef.readFileSync('a') as string;
({size: 1}) as fsType.Stats;
declare const fto: fsTypeof;
fto.readFileSync('a') as string;
promises.readFile('a') as Promise<string>;
readFileSync('a') as string;
({size: 1}) as Stats;
fsStar.readFileSync('a') as string;
fsStar.promises.readFile('a') as Promise<string>;
fsReq.readFileSync('a') as string;
fsReq.promises.readFile('a') as Promise<string>;

class MyReadStream extends fs.ReadStream {
  extra(): number {
    return 1;
  }
}
new MyReadStream().resume().extra() as number;

fs2.readFileSync('a') as string;
fs2.promises.readFile('a') as Promise<string>;
({size: 1}) as fs2.Stats;
({fd: 1}) as fs2.promises.FileHandle;
p2.readFile('a') as Promise<string>;
rfs2('a') as string;
({size: 1}) as Stats2;
fs2Star.readFileSync('a') as string;
fs2Req.readFileSync('a') as string;

pathStar.join('a', 'b') as string;
({base: 'x'}) as pathStar.ParsedPath;
join('a', 'b') as string;
({base: 'x'}) as ParsedPath;

// Synthetic default must not leak onto namespace objects
fs.default; // ERROR
fsStar.default; // ERROR
fs.promises.default; // ERROR
fs2.default; // ERROR

// 2. Implicit declare module unified with explicit
import implicitFsp from 'implicit-fs-promises';
import implicitWrap from 'implicit-fs-wrap';
import implicitEsm from 'implicit-esmodule'; // ERROR

implicitFsp.readFile('a') as Promise<string>;
({fd: 1}) as implicitFsp.FileHandle;
implicitWrap.promises.readFile('a') as Promise<string>;
implicitWrap.promises.default; // ERROR

// 3. Explicit default exports are not clobbered; `export *` excludes `default`
import expDef from 'explicit-default';
import reexpDef from 'reexport-of-explicit-default';
import nsDef from 'ns-as-default';
import namedDef from 'named-as-default';
import ovDef from 'overloaded-default-and-star';

expDef as string;
reexpDef.helper() as number;
reexpDef as string; // ERROR
reexpDef.default; // ERROR
nsDef.readFile('a') as Promise<string>;
nsDef.extra; // ERROR
namedDef as number;
namedDef.y; // ERROR
ovDef(1) as number;
ovDef('s') as string;
ovDef.promises; // ERROR

// 4. `__esModule` suppresses own synthetic default (not across `export *`)
import esmVal from 'has-esmodule-val'; // ERROR
import esmType from 'has-esmodule-type'; // ERROR
import wrapEsm from 'wrap-esmodule';

wrapEsm.foo() as number;

// 5. Re-exporting default, `export type *`, merged blocks, `import = require`
import {fsDefault} from 'reexport-default';
import typeStarFn from 'type-star-and-fn';
import merged from 'merged';
import mergedDef from 'merged-with-default';
import {getFs} from 'import-eq-consumer';

fsDefault.readFileSync('a') as string;
fsDefault.promises.readFile('a') as Promise<string>;

typeStarFn.own() as boolean;
({size: 1}) as typeStarFn.Stats;
declare const rfsType: typeof typeStarFn.readFileSync;
rfsType('a') as string;
typeStarFn.readFileSync; // ERROR

merged.f1() as number;
merged.f2() as string;
merged.promises.readFile('a') as Promise<string>;
({a: 1}) as merged.T1;
mergedDef as boolean;
mergedDef.f1; // ERROR

getFs().readFileSync('a') as string;
getFs().promises.readFile('a') as Promise<string>;

// 6. Empty star module reports ENoNamedExport, not EOnlyDefaultExport
import {missing} from 'empty-decl-star'; // ERROR

// 7. Discovered ambient `.d.mts` declare module gets synthetic default
import ambDmts from 'ambient-from-dmts';
ambDmts.ping() as string;

// 8. Standalone `.d.ts` / `.d.cts` / `.d.mts` / `.ts`
import sFs from './standalone_fs';
import sWrap from './standalone_wrapper';
import * as nsDefType from './def_type_wrap';
import defTypeWrap from './def_type_wrap';
import {ns as typesOnlyNs} from './reexp_types_only';
import typesOnlyDef from './types_only';
import typeDefOnly from './type_default_only'; // ERROR
import typeEsmOnly from './type_esmodule_only'; // ERROR
import dtsCjs from './dts_cjs.cjs';
import dtsEsm from './dts_esm.mjs'; // ERROR
import dmtsTypesDef from './dmts_types_only.mjs'; // ERROR
import tsImpl from './ts_impl'; // ERROR

sFs.readFileSync('a') as string;
sFs.promises.readFile('a') as Promise<string>;
({size: 1}) as sFs.Stats;
sWrap.readFileSync('a') as string;
sWrap.promises.readFile('a') as Promise<string>;
({size: 1}) as sWrap.Stats;
defTypeWrap.bar as number;
type Leak1 = nsDefType.default; // ERROR
type Leak2 = defTypeWrap.default; // ERROR
typesOnlyNs.default; // ERROR
({x: 1}) as typesOnlyDef.OnlyIface;
dtsCjs.g() as string;

// 9. Flow `.js` declare modules remain unchanged (no synthetic default)
import flowEs from 'flow-es'; // ERROR
import flowStar from 'flow-star'; // ERROR

// 10. Assertion functions (including optional chaining) through synthetic default
import assertMod from './assert_mod';
const assertMod2 = require('./assert_mod');
function testAssert(a: ?string, b: ?string): [string, string] {
  assertMod?.ok(a != null);
  assertMod2?.ok(b != null);
  return [a, b];
}
