/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Setter with return type annotation is rejected by TypeScript (TS1095)
declare class S5 {
  set foo(v: number): void;
}
