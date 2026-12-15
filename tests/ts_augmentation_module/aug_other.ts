/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {Widget} from './target';

declare module 'libmod' {
  interface LibThing {
    widget: Widget;
    idCopy: LibThing['id'];
  }
  function extraLib(): LibThing;
}

declare module 'pkg' {
  interface PkgThing {
    widget: Widget;
  }
}

declare module './munged' {
  interface MungedThing {
    widget: Widget;
  }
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

declare module './target' {
  const notAmbient = 1; // error: unsupported in an augmentation
}

export {};
