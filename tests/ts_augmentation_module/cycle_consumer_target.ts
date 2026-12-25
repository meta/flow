/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {T, M} from './cycle_target';

declare const t: T;
declare const m: M;

t.a as number;
t.b as string;
t.b as number; // error: string ~> number
m.m as string;
m.m as number; // error: string ~> number
