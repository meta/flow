/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// The aliases precede their targets and refer to the same provider by different paths.
export {copy as again} from './index';
export {run as copy} from '.';
export {default as run} from './impl';

// Import-then-export has the same dependency as a re-export from the barrel.
import {run as imported} from '.';
export {imported as default};

// Value-form syntax must not promote a type-only binding to a value.
export type Id = number;
export {Id as Key} from '.';
export type {Id as Explicit} from '.';

// A named alias of a value supplied by a type star is still type-only.
export type * from './impl';
export {helper as helperAlias} from '.';

// A module cycle is not an alias cycle, even for a second name pointing back at viaBridge.
export {hop as viaBridge} from './bridge';
export function other(x: boolean): number;
