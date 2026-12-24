/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare namespace AmbientClassesInvalid {
  class BadClass {
    [key: 'a']: number; // parse error in TS
    static [key: 1 | 2]: string; // parse error in TS
  }
}
