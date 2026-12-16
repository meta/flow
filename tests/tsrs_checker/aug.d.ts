/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type { Badge } from './aug_types';

declare module './dep' {
  interface User {
    badge?: Badge;
  }
  namespace Models {
    interface Box<T> {
      tag?: Badge;
    }
  }
  export type ExtraBadge = Badge;
  export const extraVersion: number;
}

declare module './reexport_barrel' {
  interface ReexportedWidget {
    meta?: Badge;
  }
  namespace ReexportedNs {
    export type Tag = string;
    export const ver: number;
  }
}
