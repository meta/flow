/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export {};

declare global {
  interface BrandNewGlobal {
    second: string;
  }

  interface Array<T> {
    customFirst(): T;
  }

  interface MutualB {
    a: MutualA;
    bVal: boolean;
  }

  interface NewGlobalClass {
    b: string;
  }

  function multiGlobalFn(x: string): string;

  namespace newFnWithTypeNs {
    type Res = string;
  }
}
