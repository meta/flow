/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export {};

import * as console from 'node:console';
import {DepPayload} from './dep';

const localValOnly: 'val-tok' = 'val-tok';
type globalFnWithNs = never;
const globalFnWithIface = 'local';

declare global {
  interface Console extends console.Console {}

  var console: Console;

  // Value-only `var DepPayload` must not shadow imported type `DepPayload`.
  interface UsesImportedTypeWithSameNameVar {
    payload: DepPayload;
  }
  var DepPayload: number;

  // Type-only `interface localValOnly` must not shadow outer `const localValOnly` in `typeof`.
  interface localValOnly {
    tag: string;
  }
  var localValOnlyCopy: typeof localValOnly;

  // Self-merged `var` + type-only `namespace` inside `declare global`.
  var SelfMergedVarNs: SelfMergedVarNs.Inner;
  namespace SelfMergedVarNs {
    export interface Inner {
      ok: boolean;
    }
  }

  // Global function+namespace in `global_values` still shadows local type when redeclared in
  // `declare global`.
  function globalFnWithNs(n: number): void;
  interface UsesGlobalFnNs {
    r: globalFnWithNs.Old;
  }

  // Global function still shadows local value in `typeof` when an interface of the same
  // name is declared in `declare global`.
  interface globalFnWithIface {
    extra?: boolean;
  }
  type GlobalFnWithIfaceTypeof = typeof globalFnWithIface;
}
