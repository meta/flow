/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export {};

declare global {
  declare module "nested" { // ERROR
    declare export const nestedValue: string;
  }

  const initialized: string = "value"; // ERROR

  declare global { // ERROR
    const nestedGlobal: string;
  }
}
