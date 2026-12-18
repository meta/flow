/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {fixed} from './other';

export const n: number = fixed;
export const s1: string = myWin.mid.leaf;
export const s2: string = myWin.inlineLeaf;
export const s3: string = myWin.cyc.a.val;
export const s4: string = myWin.dtsTag;
export const ev: number = myWin.customEvent.customProp;
export const en: number = GlobalNumEnum.A;
export const um: number = myWin.unannotatedMethod();
declare const umdMid: UmdRecheck.UmdMid;
export const umdLeaf: string = umdMid.mid.leaf;
