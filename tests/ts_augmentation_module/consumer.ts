/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {getLibThing, extra} from 'libmod';

const thing = getLibThing();
export const color: 'red' | 'blue' = thing.color;
export const flag: boolean = thing.local.flag;
export const selfId: number = thing.self.id;
export const idCopy: number = thing.idCopy;
export const extraId: number = extra().id;

export const badColor: number = thing.color; // error
