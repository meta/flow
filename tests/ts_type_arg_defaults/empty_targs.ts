/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

type Foo<T = number> = [T];
// Empty type argument list is a parse error in TypeScript
const b: Foo<> = [1]; // ERROR
