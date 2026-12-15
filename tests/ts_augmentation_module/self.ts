/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// A module that augments itself.
export interface Self {
  a: number;
}

export declare function getSelf(): Self;

declare module './self' {
  interface Self {
    b: string;
  }
}
