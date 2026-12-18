/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare module 'flow-ambient-mod' {
  declare const KEY_CTOR: 'constructor';

  declare export class FlowDeclClsCtor {
    constructor(x: string): void;
    [KEY_CTOR]?(x: number): void;
  }

  declare export class FlowDeclClsCompOptCtor {
    [KEY_CTOR]?(x: number): void;
  }

  export interface FlowBase {
    baseMethod(): number;
  }
}
