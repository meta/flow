/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare namespace LibNs {
  const Ctor: {new(): {libId: number}};
}

declare module 'libmod' {
  declare export interface LibThing {
    id: number;
  }

  declare export function getLibThing(): LibThing;
}
