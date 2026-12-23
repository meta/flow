/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// A concrete default export at the end of the alias chain.
export default function run(x: number): string;

// A type star forwards this value only for use in type positions.
export function helper(x: number): string;
