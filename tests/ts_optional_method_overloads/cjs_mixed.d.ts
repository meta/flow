/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const KEY_M = 'm' as const;
interface CjsMixed {
  tag: string;
  m(x: string): number;
  [KEY_M]?(x: number): string;
}
declare const cjsMixed: CjsMixed;
export = cjsMixed;
