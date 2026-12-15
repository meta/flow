/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare namespace NodeJS {
  interface Process {
    pid: number;
  }
}

declare var process: NodeJS.Process;
declare var scriptCond: {x: number};

declare var badNumStr: number;
declare var badWidened: number;
declare var badObj: {a: number};
declare var ambientBad: number;
declare var importedSame: number;
declare var importedDiff: string;
declare let tsLet: number;
