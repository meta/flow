/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// .ts library declaring an interface that extends an object-typed upper.
// In .ts the relaxation accepts this; the resulting interface type is
// exported and used from a .js consumer next door.

export type Base = {a: number; b: string};
type Selected = {[P in "a"]: Base[P]};
export interface Ext extends Selected {
  c: boolean;
}
