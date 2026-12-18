/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {DepPayload} from './dep';
export * from './dep';

type Array = {tag: 'shadowed-array'};

export interface UmdImported {
  payload: DepPayload;
  shadowed: Array;
}
export declare class Object {
  customProp: number;
}
export declare function makeUmd(): UmdImported;

export as namespace UmdWithImports;
