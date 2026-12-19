/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare namespace LibWithExportEmpty {
  interface Hidden {
    x: number;
  }
  export interface Shown {
    h: Hidden;
  }
  export {};
}

declare namespace LibNoExportDecl {
  interface Implicit {
    a: number;
  }
  export interface Explicit {
    b: string;
  }
}
