/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare module "exported" {
  export function format(x: unknown): string;
  export namespace format {
    const custom: unique symbol;
  }
  export interface Formattable {
    [format.custom](): string;
  }
  export class Pool {
    constructor();
  }
  export namespace Pool {
    const size: number;
  }
  export type Size = typeof Pool.size;

  // As `promisify` in `@types/node`.
  export interface Custom<T> {
    [run.custom]: T;
  }
  export function run<T>(x: Custom<T>): T;
  export function run(x: string): string;
  export namespace run {
    const custom: unique symbol;
  }
}
