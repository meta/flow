/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

record R {
  default: number,
  1: number = 1,
  value: string,
  method() {}
  static item: number = 2,
  static make() {}
}
const result = R {...base, child: S {value: 1}};
