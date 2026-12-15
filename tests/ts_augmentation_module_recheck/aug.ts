/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {CycB} from './cyc_b';
import type {Mid} from './dep';
import type {DtsTag} from './dep_dts';
import type {Event} from './my_event';

declare module './target' {
  interface Widget {
    mid: Mid;
    inlineLeaf: import('./trans2').Leaf;
    cyc: CycB;
    dtsTag: DtsTag;
    customEvent: Event;
    unannotatedMethod();
  }
}

declare module 'libmod' {
  interface LibThing {
    mid: Mid;
  }
}

export {};
