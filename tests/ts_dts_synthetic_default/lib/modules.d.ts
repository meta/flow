/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare module "node:fs/promises" {
  export function readFile(p: string): Promise<string>;
  export interface FileHandle {
    fd: number;
  }
}

declare module "node:fs" {
  export * as promises from "node:fs/promises";
  export function readFileSync(p: string): string;
  export interface Stats {
    size: number;
  }
  export class ReadStream {
    resume(): this;
  }
}

declare module "fs" {
  export * from "node:fs";
}

declare module "node:path" {
  namespace path {
    interface ParsedPath {
      base: string;
    }
    function join(...paths: string[]): string;
  }
  export = path;
}

declare module "path-star" {
  export * from "node:path";
}

declare module "implicit-fs-promises" {
  function readFile(p: string): Promise<string>;
  interface FileHandle {
    fd: number;
  }
}

declare module "implicit-fs-wrap" {
  export * as promises from "implicit-fs-promises";
}

declare module "implicit-esmodule" {
  const __esModule: true;
  function bar(): number;
}

declare module "explicit-default" {
  export function helper(): number;
  const def: string;
  export default def;
}

declare module "reexport-of-explicit-default" {
  export * from "explicit-default";
}

declare module "ns-as-default" {
  export * as default from "node:fs/promises";
  export function extra(): boolean;
}

declare module "named-as-default" {
  const x: number;
  export { x as default };
  export function y(): string;
}

declare module "overloaded-default-and-star" {
  export * as promises from "node:fs/promises";
  export default function f(x: number): number;
  export default function f(x: string): string;
}

declare module "has-esmodule-val" {
  export const __esModule: true;
  export function foo(): number;
}

declare module "has-esmodule-type" {
  export type __esModule = true;
  export function foo(): number;
}

declare module "wrap-esmodule" {
  export * from "has-esmodule-val";
}

declare module "reexport-default" {
  export { default as fsDefault } from "node:fs";
}

declare module "type-star-and-fn" {
  export type * from "node:fs";
  export function own(): boolean;
}

declare module "merged" {
  export function f1(): number;
  export interface T1 {
    a: number;
  }
}

declare module "merged" {
  export * as promises from "node:fs/promises";
  export function f2(): string;
}

declare module "merged-with-default" {
  export function f1(): number;
}

declare module "merged-with-default" {
  const def: boolean;
  export default def;
}

declare module "import-eq-consumer" {
  import fsMod = require("node:fs");
  export function getFs(): typeof fsMod;
}

declare module "empty-decl-inner" {}

declare module "empty-decl-star" {
  export * from "empty-decl-inner";
}
