/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

type Mid = [boolean, ...string[], number];
declare const ss: string[];
const okMid: Mid = [true, ...ss, 1]; // ok
const badMid: Mid = [true, ...ss, 'x']; // error: string ~> number

declare function wrapMid<T extends Mid>(x: T): T;
const wrapped: Mid = wrapMid([true, ...ss, 1]); // ok
const wrappedLit = wrapMid([true, 'a', 1]); // ok
wrappedLit as Mid; // ok

type Lead = [...string[], number];
declare function wrapLead<T extends Lead>(x: T): T;
const wrappedLead = wrapLead(['a', 1]); // ok
wrappedLead as Lead; // ok
