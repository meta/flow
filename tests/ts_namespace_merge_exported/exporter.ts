/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export declare function format(x: unknown): string;
export declare namespace format {
  const custom: unique symbol;
}
export interface Formattable {
  [format.custom](): string;
}
export declare class Pool {
  constructor();
}
export declare namespace Pool {
  const size: number;
}
export type Size = typeof Pool.size;

// `run` and the types of its parameter depend on each other.
export interface Custom<T> {
  [run.custom]: T;
}
export interface Custom<T> {
  [run.merged]: T;
}
export type CustomObject<T> = {[run.custom]: T};
export declare class CustomClass<T> {
  [run.custom]: T;
  static [run.custom]: string;
}
export declare function run<T>(
  x: Custom<T> | CustomObject<T> | CustomClass<T>,
): T;
export declare function run(x: string): string;
export declare namespace run {
  const custom: unique symbol;
  const merged: unique symbol;
}
