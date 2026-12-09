/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {DualFoo} from './class_namespace_cycle_extends';

export interface SubDual extends DualFoo {
  b: string;
}

declare const sd: SubDual;
const a: number = sd.a;
const self_: SubDual = sd.self();
const badSelf: number = sd.self(); // ERROR
