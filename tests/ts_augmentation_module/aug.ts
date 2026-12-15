/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {Color} from './dep';

type Local = {flag: boolean};

declare module 'libmod' {
  interface LibThing {
    color: Color;
    local: Local;
    self: LibThing;
    idCopy: LibThing['id'];
  }
  function extra(): LibThing;
  const notAmbient = 1; // error: unsupported in an augmentation
}

// Doesn't resolve, so it augments nothing, and its names are its own.
declare module './missing' {
  interface Missing {
    other: Other;
  }
  interface Other {
    missing: Missing;
  }
}

export {};
