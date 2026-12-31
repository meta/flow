// @flow

// Bare side-effect import of a discovered ambient .d.ts package succeeds.
import 'pkg-ambient-side-effect';

// Globals declared by the discovered .d.ts and configured [libs] are in scope.
const okNum: number = SideEffectNs.setup(sideEffectGlobal);
const okConfigured: string = configuredLibGlobal;
const okInDir: number = inDirLibGlobal;

// Imports with bindings, empty named specifiers, type imports, require, and re-exports still error.
import {x} from 'pkg-ambient-side-effect'; // error: cannot-resolve-module
import {} from 'pkg-ambient-side-effect'; // error: cannot-resolve-module
import def from 'pkg-ambient-side-effect'; // error: cannot-resolve-module
import * as ns from 'pkg-ambient-side-effect'; // error: cannot-resolve-module
import type {T} from 'pkg-ambient-side-effect'; // error: cannot-resolve-module
require('pkg-ambient-side-effect'); // error: cannot-resolve-module
export * from 'pkg-ambient-side-effect'; // error: cannot-resolve-module

// Bare side-effect imports of configured [libs] .d.ts files still error.
import './libs/configured'; // error: cannot-resolve-module
import './libs_dir/in_dir'; // error: cannot-resolve-module

export {okNum, okConfigured, okInDir, x, def, ns};
export type {T};
