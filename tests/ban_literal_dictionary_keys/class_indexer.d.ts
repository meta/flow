/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare namespace AmbientClasses {
  class OkClass {
    [key: string]: number; // ok
    static [key: number]: string; // ok
  }

  class SelfKeyofClass {
    k: string;
    [key: keyof this]: number; // error: keyof this is 'k' (must not panic)
  }
}
