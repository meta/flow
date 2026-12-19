/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export {};

import {DepPayload} from './dep';

type TargetTypeOnly = {fromAug: string};
const targetValOnly = 'local';

declare module './target' {
  // Value-only `const DepPayload` must not shadow imported type `DepPayload`.
  interface AugUsesImportedDep {
    p: DepPayload;
  }
  const DepPayload: number;

  // Target-exported type `TargetTypeOnly` still shadows local `type TargetTypeOnly`.
  const TargetTypeOnly: number;
  interface AugUsesTargetTypeOnly {
    x: TargetTypeOnly;
  }

  // Target-exported value `targetValOnly` still shadows local `const targetValOnly` in `typeof`.
  interface targetValOnly {
    flag: boolean;
  }
  type AugTargetValOnlyTypeof = typeof targetValOnly;
}
