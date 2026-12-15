/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {fixed} from './other';
import {widget} from './target';
import {getLibThing} from 'libmod';

export const n: number = fixed;
export const sz: number = widget.size;
export const s1: string = widget.mid.leaf;
export const s2: string = widget.inlineLeaf;
export const s3: string = widget.cyc.a.val;
export const s4: string = widget.dtsTag;
export const ev: number = widget.customEvent.customProp;
export const um: number = widget.unannotatedMethod();
export const lib: string = getLibThing().mid.leaf;
