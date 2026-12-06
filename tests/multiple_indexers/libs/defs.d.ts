/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare interface MergedLib {
  [index: number]: number;
}
declare interface MergedLib {
  [name: string]: string;
}

declare interface FormLike {
  readonly length: number;
  readonly action: string;
  [index: number]: Elem;
  [name: string]: any;
}

declare class Elem {
  tagName: string;
}

declare class SubElem extends Elem {
  sub: boolean;
}

declare class MultiClass {
  [index: number]: Elem;
  [name: string]: any;
}
