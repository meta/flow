/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// leading unicode comment — must not panic on UTF-8 boundaries
// @ts-nocheck -- semantic errors in this file must be skipped

function untypedHelper(a, b) {
  return a + b;
}

const wrong: number = 'ignored under @ts-nocheck';
export const nocheckOk: number = untypedHelper(1);
export { wrong };
