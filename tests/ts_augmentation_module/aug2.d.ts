/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export {};

declare module './target' {
  interface BrandNew {
    second: string;
  }

  interface MutualB {
    a: MutualA;
    bVal: boolean;
  }

  interface NewClass {
    b: string;
  }

  function multiFn(x: string): string;

  namespace newFnWithTypeNs {
    type Res = string;
  }
}
