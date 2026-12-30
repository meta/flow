/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

interface CjsInst {
  _prop: number;
  _method(this: unknown): string;
}
declare const inst: CjsInst;
export = inst;
