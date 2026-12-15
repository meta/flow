/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { greet, overload, Models, Color, type User } from './dep';
import { makeFlowRecord, type FlowRecord } from './flow_dep';

const okUser: User = { id: 1, name: 'Alice' };
const msg: string = greet(okUser);
const n: number = overload(42);
const s: string = overload('hi');
const boxed: Models.Box<number> = Models.wrap(123);
const c: Color = Color.Red;

// Cross-language import from a Flow .js file via Flow's PackedTypeSig!
const rec: FlowRecord = makeFlowRecord(10, 'items');
const recCount: number = rec.count;
const badFlowArg: FlowRecord = makeFlowRecord('wrong', 'items'); // error: TS2345

// Expected TS errors reported through Flow's error pipeline:
const badAssign: number = msg; // error: TS2322
const badProp: number = okUser.missing; // error: TS2339
const badCall: string = greet(); // error: TS2554
const badBox: Models.Box<string> = boxed; // error: TS2322

// @ts-expect-error suppresses a real TS error cleanly:
const suppressed: number = 'still ok';

// @ts-expect-error with no error produces TS2578:
const unusedExpect: number = 123;

export { msg, n, s, boxed, c, recCount, badFlowArg, badAssign, badProp, badCall, badBox, suppressed, unusedExpect };
