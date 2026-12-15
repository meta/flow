/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare var flowThenTsSame: number;
declare var flowThenTsDiff: string; // ERROR
declare var flowLet: number; // ERROR: libdef-override

declare module "process" {
  global {
    var process: NodeJS.Process;
    namespace process {
      type Event = string;
    }
  }
}

declare var scriptCond: typeof globalThis extends {
  onmessage: any;
  scriptCond: infer T;
}
  ? T
  : {y: string};

declare var badNumStr: string; // ERROR
declare var badWidened: number | string; // ERROR
declare var badObj: {a: string}; // ERROR
var ambientBad: string; // ERROR
declare var tsLet: number; // ERROR: libdef-override
