/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {ImportedNum} from './dep';

export {};

declare global {
  var AbortController: typeof globalThis extends {
    onmessage: any;
    AbortController: infer T;
  }
    ? T
    : {fallback: true};

  var console: Console;

  var augDup: number;
  var augDup: number;
  var augBad: number;
  var augBad: string; // ERROR

  var importedSame: ImportedNum;
  var importedDiff: ImportedNum; // ERROR
  var multiBlockBad: number;
}

declare global {
  var multiBlockBad: string; // ERROR
}
