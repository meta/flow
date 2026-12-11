/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export * as promises from "./standalone_promises";
export function readFileSync(p: string): string;
export interface Stats {
  size: number;
}
