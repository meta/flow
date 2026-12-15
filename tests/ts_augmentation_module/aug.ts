/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {Color} from './dep';
import type {Widget} from './target';

type Local = {flag: boolean};

declare module './target' {
  interface Widget {
    color: Color;
    local: Local;
    self: Widget;
    options: Options;
    nameCopy: Widget['name'];
    colorCopy: import('./dep').Color;
  }
  interface Options {
    color?: Color;
  }
  function extra(): Widget;
  const notAmbient = 1; // error: unsupported in an augmentation
}

declare module 'pkg' {
  interface PkgThing {
    widget: Widget;
  }
}

declare module 'libmod' {
  interface LibThing {
    color: Color;
    local: Local;
    self: LibThing;
    idCopy: LibThing['id'];
  }
  function extra(): LibThing;
}

declare module './munged' {
  interface MungedThing {
    color: Color;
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

export {};
