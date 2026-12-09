/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// @flow

import type {Linter, C, f, AliasA, MutualNS} from './class_namespace_cycle_extends';
import type {SubDual} from './class_namespace_cycle_extends_ts_user';

declare const p: Linter.Processor;
p.name as ?string;
p.clone() as Linter.Processor;
p.clone() as number; // ERROR

declare const c: C.Child;
c.clone() as C.Child;
c.clone() as number; // ERROR

declare const fc: f.Child;
fc.clone() as f.Child;
fc.clone() as number; // ERROR

declare const ac: AliasA.Child;
ac.clone() as AliasA.Child;
ac.clone() as number; // ERROR

declare const ma: MutualNS.A;
ma.a as number;
ma.b as string;
ma.b as number; // ERROR

declare const sd: SubDual;
sd.a as number;
sd.self() as SubDual;
sd.self() as number; // ERROR
