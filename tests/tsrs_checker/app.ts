/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import { greet, overload, Models, Color, TaggedItem, extraVersion, type User, type ExtraBadge } from './dep';
import { ReexportedNs, type ReexportedWidget } from './reexport_barrel';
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

// Module augmentation (`declare module './dep'` in `aug.d.ts` importing `Badge` from `aug_types.ts`):
const augOk: User = { id: 2, name: 'Bob', badge: { label: 'pro' } };
const augExtra: ExtraBadge = { label: 'extra' };
const augVer: number = extraVersion;
const augBad: User = { id: 3, name: 'Eve', badge: 42 }; // error: TS2322

// Sub-interface inside an augmented namespace inherits augmented parent members without duplication:
const labeledOk: Models.LabeledBox<number> = { value: 1, label: 'ok', tag: { label: 't' } };
const labeledBad: Models.LabeledBox<number> = { value: 1, label: 'bad', tag: 99 }; // error: TS2322

// Constructor parameter properties (`public readonly id`, `private readonly secret`, defaulted `label`):
const item = new TaggedItem(7, 'hidden');
const itemId: number = item.id;
const itemLabel: string = item.label;
const badItem = new TaggedItem(); // error: TS2554

// Parenthesized ?? mixed with || / && must not emit false-positive TS5076:
const mixedNullish: boolean = (msg ?? '') === '' || n > 0;
const mixedNullish2: string = (msg || '') ?? 'fallback';

// Module augmentation through an `export *` barrel preserves original members and merges augmented ones:
const reexportedOk: ReexportedWidget = { id: 'w1', meta: { label: 'm' } };
const reexportedNsTag: ReexportedNs.Tag = 'ok';
const reexportedNsVer: number = ReexportedNs.ver;
const reexportedBad: ReexportedWidget = { id: 'w2', meta: 123 }; // error: TS2322

// Intrinsic string manipulation utility types from tslib (`type Uppercase<S extends string> = intrinsic`):
const upperOk: Uppercase<'hello'> = 'HELLO';
const upperBad: Uppercase<'hello'> = 'hello'; // error: TS2322

export { msg, n, s, boxed, c, recCount, badFlowArg, badAssign, badProp, badCall, badBox, suppressed, unusedExpect, augOk, augExtra, augVer, augBad, labeledOk, labeledBad, itemId, itemLabel, badItem, mixedNullish, mixedNullish2, reexportedOk, reexportedNsTag, reexportedNsVer, reexportedBad, upperOk, upperBad };
