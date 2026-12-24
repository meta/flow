/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Ambient namespace members cannot have initializers or implementations.
declare namespace Invalid {
  export const initialized: number = 1; // ERROR
  export function implemented(): number { return 1; } // ERROR
}
