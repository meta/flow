/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {getLibThing, extra} from 'libmod';
import {make, extra as extraWidget} from './target';
import {getThing} from 'pkg';
import {getSelf} from './self';
import {Munged} from './munged';
import type {MungedThing} from './munged';

const thing = getLibThing();
export const color: 'red' | 'blue' = thing.color;
export const flag: boolean = thing.local.flag;
export const selfId: number = thing.self.id;
export const idCopy: number = thing.idCopy;
export const extraId: number = extra().id;

const widget = make({size: 1, color: 'red'});
export const widgetColor: 'red' | 'blue' = widget.color;
export const widgetFlag: boolean = widget.local.flag;
export const selfName: string = widget.self.name;
export const optionsSize: number = widget.options.size;
export const nameCopy: string = widget.nameCopy;
export const colorCopy: 'red' | 'blue' = widget.colorCopy;
export const extraName: string = extraWidget().name;
export const pkgColor: 'red' | 'blue' = getThing().widget.color;
export const selfB: string = getSelf().b;

declare const munged: MungedThing;
export const mungedColor: 'red' | 'blue' = munged.color;
export const mungedPrivate: number = new Munged()._private; // error: munged

export const badColor: number = thing.color; // error
