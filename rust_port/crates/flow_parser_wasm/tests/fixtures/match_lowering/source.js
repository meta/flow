/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

const simple = match (value) {
  1 => 'one',
  NaN => 'nan',
  _ => 'other',
};
const bound = match (getValue()) {
  [const head, ...const tail] => head,
  _ => null,
};
const empty = match (getValue()) {};
match (value) {
  {const a, b: 0} => {},
  _ => {},
}
