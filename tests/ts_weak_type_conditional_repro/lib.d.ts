/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export type HasG<F> = F extends {g?: string} ? 1 : 0;

export type GetterName<F> = F extends {readonly getter?: infer G extends string}
  ? `get:${G}`
  : never;
