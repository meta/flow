/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {
  type Dog,
  type OptOver,
  type ObjOpt,
  type ObjReq,
  type MergedOpt,
  type MergedMixed,
  DeclCls,
  DeclClsMerged,
  AmbientCls,
  sym,
  type SymIface,
  type SymObj,
  type BivOpt,
  type ThisOpt,
  type ReqOver,
  type CrossOptCtor,
  DeclOptCtor,
  SubCompCtor,
  LitComputedCtor,
  BothCtors,
  type IfaceMixedComputed,
  type CompFirst,
  type SymObjOrder,
  type CompFieldSandwich,
  type ObjMixed,
} from './defs';
import {m as cjsMixedM} from './cjs_mixed';
import type {FlowBase} from 'flow-ambient-mod';

// 1. Global libdef process.send? overloads
const p1: boolean | undefined = proc.send?.('hi');
const p2: boolean | undefined = proc.send?.('hi', {kind: 'handle'});
const p3: boolean | undefined = proc.send?.('hi', (err: Error | null) => {});
const p4: boolean | undefined = proc.send?.('hi', {kind: 'handle'}, {keepOpen: true}, (err: Error | null) => {});
const p5: boolean | undefined = proc.send?.('hi', {kind: 'handle'}, (err: Error | null) => {});
proc.send('hi'); // ERROR: unnarrowed
proc.send?.('hi', true); // ERROR: invalid args

const send = proc.send;
if (send) {
  const b1: boolean = send('hi');
  const b2: boolean = send('hi', (err: Error | null) => {});
  const b3: boolean = send('hi', {kind: 'handle'}, (err: Error | null) => {});
  send('hi', true); // ERROR: invalid args
}

// 2. Cross-libdef interface merging (later lib b_process_ext comes first)
const gm1: boolean | undefined = globalMerged.pick?.('magic');
const gm2: number | undefined = globalMerged.pick?.('other');
const gm3: string | undefined = globalMerged.pick?.(42);
globalMerged.pick('magic'); // ERROR: unnarrowed

// 3. Exported interface & object type literal overloads
declare const oo: OptOver;
const oo1: number | undefined = oo.m?.('a');
const oo2: string | undefined = oo.m?.(1);
oo.m('a'); // ERROR: unnarrowed
oo.m?.(true); // ERROR: invalid arg

declare const objOpt: ObjOpt;
const obj1: number | undefined = objOpt.m?.('a');
const obj2: string | undefined = objOpt.m?.(1);
objOpt.m('a'); // ERROR: unnarrowed
objOpt.m?.(true); // ERROR: invalid arg

declare const objReq: ObjReq;
const req1: number = objReq.m('a');
const req2: string = objReq.m(1);
objReq.m(true); // ERROR: invalid arg

// 4. Same-file interface, object type, and merged declarations (optional & mixed)
interface LocalOpt {
  m?(x: string): number;
  m?(x: number): string;
}
declare const lo: LocalOpt;
const lo1: number | undefined = lo.m?.('a');
const lo2: string | undefined = lo.m?.(1);
lo.m('a'); // ERROR: unnarrowed

type LocalObj = {
  m?(x: string): number;
  m?(x: number): string;
};
declare const lobj: LocalObj;
const lobj1: number | undefined = lobj.m?.('a');
const lobj2: string | undefined = lobj.m?.(1);
lobj.m('a'); // ERROR: unnarrowed

interface LocalMixed {
  m(x: string): number;
}
interface LocalMixed {
  m?(x: number): string;
}
declare const lm: LocalMixed;
const lm1: number | undefined = lm.m?.('a');
const lm2: string | undefined = lm.m?.(1);
const lmFn: (((x: string) => number) & ((x: number) => string)) | undefined = lm.m;
lm.m('a'); // ERROR: unnarrowed

// 5. Exported merged interfaces (both optional & mixed)
declare const mo: MergedOpt;
const mo1: number | undefined = mo.m?.('a');
const mo2: string | undefined = mo.m?.(1);
mo.m('a'); // ERROR: unnarrowed

declare const mm: MergedMixed;
const mm1: number | undefined = mm.m?.('a');
const mm2: string | undefined = mm.m?.(1);
const mmFn: (((x: string) => number) & ((x: number) => string)) | undefined = mm.m;
mm.m('a'); // ERROR: unnarrowed

// 6. Declare class, declare class + interface merge, ambient class
declare const dc: DeclCls;
const dc1: number | undefined = dc.m?.('a');
const dc2: string | undefined = dc.m?.(1);
const dcs1: number | undefined = DeclCls.s?.('a');
const dcs2: string | undefined = DeclCls.s?.(1);
const dcEmpty: DeclCls = {};

declare const dcm: DeclClsMerged;
const dcm1: number | undefined = dcm.m?.('a');
const dcm2: string | undefined = dcm.m?.(1);
dcm.m('a'); // ERROR: unnarrowed

const ac = new AmbientCls();
const ac1: number | undefined = ac.m?.('a');
const ac2: string | undefined = ac.m?.(1);
const acs1: number | undefined = AmbientCls.s?.('a');
const acs2: string | undefined = AmbientCls.s?.(1);
ac.m('a'); // ERROR: unnarrowed

// 7. Computed unique symbol keys
declare const si: SymIface;
const si1: number | undefined = si[sym]?.('a');
const si2: string | undefined = si[sym]?.(1);

declare const so: SymObj;
const so1: number | undefined = so[sym]?.('a');
const so2: string | undefined = so[sym]?.(1);

// 8. Extraction, writability, Readonly, Required, explicit this
const ooFn: (((x: string) => number) & ((x: number) => string)) | undefined = oo.m;
oo.m = undefined;
oo.m = ooFn;
oo.m = (x: string): number => 1; // ERROR: missing number overload

declare const roo: Readonly<OptOver>;
roo.m = undefined; // ERROR: cannot-write
const rooAsOo: OptOver = roo;

declare const reqoo: Required<OptOver>;
const reqoo1: number = reqoo.m('a');
const reqoo2: string = reqoo.m(1);

declare const to: ThisOpt;
const to1: number | undefined = to.m?.('a');
const to2: string | undefined = to.m?.(1);
const toFn = to.m;
toFn?.('a'); // ERROR: explicit this mismatch

// 9. Subtyping, bivariance, extends
const subEmptyObj: OptOver = {};
class EmptyCls implements OptOver {}
declare const bivImpl: {m(x: Dog): number; m(x: string): string};
const biv1: BivOpt = bivImpl;
const biv2: BivOpt = {};

interface GoodSub extends OptOver {
  m(x: string): number;
  m(x: number): string;
}

interface BadSub extends ReqOver {
  m?(x: string): number; // ERROR: widening required to optional
  m?(x: number): string;
}

// 10. Lower optional method vs upper index signature & implicit instantiation
type DictFn = {[k: string]: () => number};
declare const optMethodObj: {m?(): number};
const dictOk: DictFn = optMethodObj;
declare function inferDict<T>(x: {[k: string]: T}): T;
const inferredDict: () => number = inferDict(optMethodObj);

// 11. Optional constructor?() in-file vs cross-file consistency
interface LocalOptCtor {
  constructor?(): number;
}
declare class LocalDeclOptCtor {
  constructor?(x: number);
}
declare const crossCtor: CrossOptCtor;
declare const localCtor: LocalOptCtor;
const cc1: number | undefined = crossCtor.constructor?.();
const lc1: number | undefined = localCtor.constructor?.();
crossCtor.constructor(); // ERROR: unnarrowed
localCtor.constructor(); // ERROR: unnarrowed
new LocalDeclOptCtor(1);
new DeclOptCtor(1);
const badStaticCtor: {constructor(): number} = DeclOptCtor; // ERROR: static constructor? stays optional cross-file
new SubCompCtor('a');
new SubCompCtor(1); // ERROR: computed [KEY_CTOR] does not clobber BaseCtor constructor
new LitComputedCtor();
new LitComputedCtor(1); // ERROR: computed ['constructor']? is not a constructor
new BothCtors('a');
new BothCtors(1); // ERROR: computed ['constructor'] does not overload explicit constructor

// 12. Computed + plain method source ordering & field shadowing across files
declare const compFirst: CompFirst;
const cf1: boolean | undefined = compFirst.m?.('magic');
const cf2: number | undefined = compFirst.m?.('other');

declare const symOrder: SymObjOrder;
const sym1: boolean | undefined = symOrder[sym]?.('magic');
const sym2: number | undefined = symOrder[sym]?.('other');

declare const compSandwich: CompFieldSandwich;
const cs1: string | undefined = compSandwich.m?.(1);
compSandwich.m?.('a'); // ERROR: earlier overload shadowed by `m: boolean`

// 13. Mixed required + optional overloads in object types (in-file & cross-file parity)
type LocalObjMixed = {
  m(x: string): number;
  m?(x: number): string;
};
type LocalObjMixedRev = {
  m?(x: string): number;
  m(x: number): string;
};
declare const lom: LocalObjMixed;
declare const lomRev: LocalObjMixedRev;
declare const xom: ObjMixed;
const lom1: number | undefined = lom.m?.('a');
const lom2: string | undefined = lom.m?.(1);
const lomFn: (((x: string) => number) & ((x: number) => string)) | undefined = lom.m;
const lomRevFn: (((x: string) => number) & ((x: number) => string)) | undefined = lomRev.m;
const xomFn: (((x: string) => number) & ((x: number) => string)) | undefined = xom.m;
const eqCheck1: ObjMixed = lom;
const eqCheck2: LocalObjMixed = xom;
lom.m('a'); // ERROR: unnarrowed
lomRev.m('a'); // ERROR: unnarrowed
xom.m('a'); // ERROR: unnarrowed

// 14. Writable-method spread union and mixed Field & Method intersection emit Field
type SpreadA = {a: number; m?(x: string): number};
type SpreadB = {b: string; m?(x: number): string};
type SpreadAB = {...SpreadA, ...SpreadB};
declare const spreadMethods: SpreadAB;
const badSpreadPrint: number = spreadMethods; // ERROR: prints exact object type, not `?`
type InterSpreadB = {m?: number} & SpreadB;
declare const spreadInter: {...InterSpreadB};
const badInterPrint: number = spreadInter; // ERROR: prints exact object type, not `?`

// 15. Spread, rest destructuring, and CJS named export on mixed TS interfaces
interface LocalMixedTagged {
  tag: string;
  m(x: string): number;
}
interface LocalMixedTagged {
  m?(x: number): string;
}
declare const lmt: LocalMixedTagged;
const spLmt = {...lmt};
const spLmtM = spLmt.m;
if (spLmtM) {
  const r1: number = spLmtM('a');
  const r2: string = spLmtM(1);
}
const {tag: _lmtTag, ...restLmt} = lmt;
const restLmt1: number | undefined = restLmt.m?.('a');
const restLmt2: string | undefined = restLmt.m?.(1);

interface TsExtendsFlowBase extends FlowBase {
  tag: string;
}
declare const tefb: TsExtendsFlowBase;
const {tag: _tefbTag, ...restTefb} = tefb;
const restTefbFn: (this: TsExtendsFlowBase) => number = restTefb.baseMethod;
restTefb.baseMethod(); // ERROR: receiver missing `tag` (original `this` type preserved)

declare const imc: IfaceMixedComputed;
const {m: imcM} = {...imc};
if (imcM) {
  const r1: number = imcM('a');
  const r2: string = imcM(1);
}
if (cjsMixedM) {
  const r1: number = cjsMixedM('a');
  const r2: string = cjsMixedM(1);
}
