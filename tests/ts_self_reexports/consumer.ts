/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Value and type aliases remain distinct when imported without an explicit kind.
import {run, copy, Id, Key, Explicit} from '.';
const ok: string = run(1); // OK
const bad: number = copy(1); // ERROR
run('bad'); // ERROR
const id: Id = 'bad'; // ERROR
const key: Key = 'bad'; // ERROR
const explicit: Explicit = 1; // OK
const fromId: Key = explicit; // OK
Key; // ERROR

// Neither real cycle prevents checking the unrelated function in its module.
import {other} from './cycle';
import {other as pairOther} from './pair';
const a: number = other(true); // OK
other(1); // ERROR
const b: string = other(true); // ERROR
const c: number = pairOther(true); // OK
pairOther(1); // ERROR
const d: string = pairOther(true); // ERROR
