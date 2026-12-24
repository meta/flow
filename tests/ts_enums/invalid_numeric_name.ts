/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// A numeric member name is rejected by TypeScript (TS2452: "An enum member cannot
// have a numeric name").
enum NumericInvalid {
  "1" = 5, // ERROR: numeric name
}
