/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {
  type Animal,
  type Dog,
  type I,
  type IOver,
  type IOpt,
  type ObjMethods,
  type IRO,
  type Handler,
  type PropHandler,
  type Derived,
  type Merged,
  type ISym,
  type IThis,
  type MappedI,
  type TsPick,
  type CustomRO,
  type Mutable,
  type MappedHandler,
  sym,
  DeclClass,
  TsClass,
  objLit,
  objLitConst,
  objLitFrozen,
  handlerLit,
} from './lib';
import {type FlowI, type FlowObj, FlowClass, flowObjLit} from './flow_lib';

// 1. Basic interface method (dot and bracket)
declare const i: I;
i.m = (x: number) => {}; // OK
i.m = (x: string) => {}; // ERROR: incompatible
i['m'] = (x: number) => {}; // OK
i['m'] = (x: string) => {}; // ERROR: incompatible
i.m = x => {
  const _n: number = x; // OK: contextual typing
};

// 2. Overloaded interface method
declare const iover: IOver;
declare function implOver(x: number): number;
declare function implOver(x: string): string;
iover.m = implOver; // OK
iover.m = (x: number | string): any => x; // OK
iover.m = (x: number): number => x; // ERROR: missing string overload

// 3. Optional interface method
declare const iopt: IOpt;
iopt.m = (x: number) => {}; // OK
iopt.m = undefined; // OK
iopt.m = (x: string) => {}; // ERROR: incompatible

// 4. Object type literal methods (both imported and local)
declare const o: ObjMethods;
o.m = (x: number) => {}; // OK
o.m = (x: string) => {}; // ERROR: incompatible
o.opt = (x: number) => {}; // OK
o.opt = undefined; // OK

declare const localObj: { m(x: number): void; opt?(x: number): void };
localObj.m = (x: number) => {}; // OK
localObj.m = (x: string) => {}; // ERROR: incompatible
localObj.opt = (x: number) => {}; // OK
localObj.opt = undefined; // OK

// 5. Readonly<I>, Readonly<ObjMethods>, custom mapped readonly, -readonly
declare const roi: Readonly<I>;
roi.m = (x: number) => {}; // ERROR: cannot-write
roi['m'] = (x: number) => {}; // ERROR: cannot-write

declare const roo: Readonly<ObjMethods>;
roo.m = (x: number) => {}; // ERROR: cannot-write

declare const cro: CustomRO<I>;
cro.m = (x: number) => {}; // ERROR: cannot-write

declare const mut: Mutable<Readonly<I>>;
mut.m = (x: number) => {}; // OK

// 6. declare class and class methods (instance and static)
declare const dc: DeclClass;
dc.m = (x: number) => {}; // OK
dc.m = (x: string) => {}; // ERROR: incompatible
DeclClass.sm = (x: number) => {}; // OK
DeclClass.sm = (x: string) => {}; // ERROR: incompatible
dc.rp = (x: number) => {}; // ERROR: cannot-write

const c = new TsClass();
c.m = (x: number) => {}; // OK
TsClass.sm = (x: number) => {}; // OK

// 7. readonly function property
declare const iro: IRO;
iro.m = (x: number) => {}; // ERROR: cannot-write

// 8. Method bivariance preserved on write AND subtyping
declare const h: Handler;
declare const ph: PropHandler;
h.handle = (d: Dog) => {}; // OK: method bivariance on write
ph.handle = (d: Dog) => {}; // ERROR: function property is contravariant
declare const objNarrowProp: { handle: (d: Dog) => void };
const h2: Handler = objNarrowProp; // OK: method bivariance on subtyping
const ph2: PropHandler = objNarrowProp; // ERROR: function property is contravariant

// 9. Mapped types { [K in keyof I]: I[K] }, Pick, Omit
declare const mi: MappedI;
mi.m = (x: number) => {}; // OK
mi.m = (x: string) => {}; // ERROR: incompatible
declare const mh: MappedHandler;
mh.handle = (d: Dog) => {}; // OK: bivariant mapped method

declare const picked: TsPick<I, 'm'>;
picked.m = (x: number) => {}; // OK
declare const omitted: Omit<I, 'other'>;
omitted.m = (x: number) => {}; // OK
declare const pickedRO: TsPick<Readonly<I>, 'm'>;
pickedRO.m = (x: number) => {}; // ERROR: cannot-write
declare const omittedRO: Omit<Readonly<I>, 'other'>;
omittedRO.m = (x: number) => {}; // ERROR: cannot-write

// Readonly<T> subtyping against writable methods matches TS (`readonly` only blocks writes)
declare const roSet: Readonly<Set<number>>;
const roSetAsReadonlySet: ReadonlySet<number> = roSet; // OK
function takeReadonlySet<TSet extends ReadonlySet<number>>(s: TSet): TSet {
  return s;
}
takeReadonlySet(roSet); // OK
const roObjAsObj: { m(): void } = null as any as Readonly<{ m(): void }>; // OK
const roiAsI: I = roi; // OK
roSet.add = (v: number) => roSet as any; // ERROR: cannot-write
roSet.difference = ((other: any) => new Set()) as any; // ERROR: cannot-write

// 10. Inheritance, merged interfaces, computed symbol methods
declare const der: Derived;
der.b = (x: number) => {}; // OK
der.b = (x: string) => {}; // ERROR: incompatible

declare const merged: Merged;
merged.m = implOver; // OK
merged.m = (x: number): number => x; // ERROR: missing string overload

declare const isym: ISym;
isym[sym] = (x: number) => {}; // OK
isym[sym] = (x: string) => {}; // ERROR: incompatible
declare const roisym: Readonly<ISym>;
roisym[sym] = (x: number) => {}; // ERROR: cannot-write

// 11. Object literal, as const, Object.freeze, spread of Readonly, bivariant object literal methods
objLit.m = (x: number) => {}; // OK
objLit.m = (x: string) => {}; // ERROR: incompatible
objLitConst.m = (x: number) => {}; // ERROR: cannot-write
objLitFrozen.m = (x: number) => {}; // ERROR: cannot-write

const localLit = { m(x: number) {} };
localLit.m = (x: number) => {}; // OK
const localConst = { m(x: number) {} } as const;
localConst.m = (x: number) => {}; // ERROR: cannot-write

const localHandlerLit = { handle(a: Animal) {} };
localHandlerLit.handle = (d: Dog) => {}; // OK: object literal method bivariance
handlerLit.handle = (d: Dog) => {}; // OK: exported object literal method bivariance
const recHandlerLit = {
  handle(a: Animal): void {
    recHandlerLit.handle(a);
  },
};
recHandlerLit.handle = (d: Dog) => {}; // OK: recursive object literal method bivariance
const localPropLit = { handle: (a: Animal) => {} };
localPropLit.handle = (d: Dog) => {}; // ERROR: function property is contravariant

const spreadRO = { ...roi };
spreadRO.m = (x: number) => {}; // OK: spread produces mutable object

const frozenI = Object.freeze(i);
frozenI.m = (x: number) => {}; // ERROR: cannot-write

// TS spread of a Flow object is consistently writable regardless of sibling properties
declare const foSpread: FlowObj;
const tsSpreadFlow1 = { ...foSpread };
tsSpreadFlow1.m = (x: number) => {}; // OK
const tsSpreadFlow2 = { ...foSpread, x: 1 };
tsSpreadFlow2.m = (x: number) => {}; // OK

// Class `constructor` method slot stays consistently non-writable
c.constructor = () => {}; // ERROR: cannot-write
dc.constructor = () => {}; // ERROR: cannot-write

// 12. Union and intersection with Readonly
declare const u1: I | Readonly<I>;
u1.m = (x: number) => {}; // ERROR: cannot-write (union with Readonly)
declare const n1: I & Readonly<I>;
n1.m = (x: number) => {}; // OK: intersection with writable is writable

// 13. Explicit `this` parameter on method
declare const it: IThis;
it.m = function (this: IThis, x: number) {}; // OK
it.m = function (this: number, x: number) {}; // ERROR: incompatible `this`
it.m = (x: number) => {}; // OK

// 14. Readonly<Partial<I>> and Partial<Readonly<I>>
declare const rpi: Readonly<Partial<I>>;
rpi.m = (x: number) => {}; // ERROR: cannot-write
declare const pri: Partial<Readonly<I>>;
pri.m = (x: number) => {}; // ERROR: cannot-write

// 15. Generic interface method covariant implicit instantiation preserved
interface Producer<T> {
  get(): T;
}
declare function combine<T>(a: Producer<T>, b: Producer<T>): T;
declare const prodNum: { get(): number };
declare const prodStr: { get(): string };
const combined: number | string = combine(prodNum, prodStr); // OK

// 16. Flow-declared methods remain non-writable even when consumed from .ts
declare const fi: FlowI;
fi.m = (x: number) => {}; // ERROR: cannot-write
declare const fo: FlowObj;
fo.m = (x: number) => {}; // ERROR: cannot-write
declare const fc: FlowClass;
fc.m = (x: number) => {}; // ERROR: cannot-write
FlowClass.sm = (x: number) => {}; // ERROR: cannot-write
flowObjLit.m = (x: number) => {}; // ERROR: cannot-write
