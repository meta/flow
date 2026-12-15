/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {widget} from './target';
import {getLibThing} from 'libmod';

export const s: string = widget.mid.leaf;
export const sz: number = widget.size;
export const lib: string = getLibThing().mid.leaf;
