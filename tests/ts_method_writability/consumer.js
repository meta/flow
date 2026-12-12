// @flow

import {
  type Animal,
  type Dog,
  type I,
  type IOver,
  type IOpt,
  type ObjMethods,
  type Handler,
  type MappedI,
  type TsOther,
  DeclClass,
} from './lib';
import {type FlowI, type FlowObj, FlowClass, flowObjLit} from './flow_lib';

// Flow .js consumer writing to a TS .d.ts global interface method (the @types/node Error.prepareStackTrace case)
Error.prepareStackTrace = (err, stack) => {
  const _name: string | null = stack[0].getFileName();
  return err.message;
}; // OK
Error.prepareStackTrace = 123; // ERROR: incompatible

// Flow .js consumer writing to imported TS interface/object/class methods
declare const i: I;
i.m = (x: number) => {}; // OK
i.m = (x: string) => {}; // ERROR: incompatible

declare const roi: Readonly<I>;
roi.m = (x: number) => {}; // ERROR: cannot-write

declare const iover: IOver;
iover.m = (x: number | string): any => x; // OK
iover.m = (x: number): number => x; // ERROR: missing string overload

declare const iopt: IOpt;
iopt.m = (x: number) => {}; // OK
iopt.m = undefined; // OK

declare const o: ObjMethods;
o.m = (x: number) => {}; // OK

declare const dc: DeclClass;
dc.m = (x: number) => {}; // OK
DeclClass.sm = (x: number) => {}; // OK

declare const h: Handler;
h.handle = (d: Dog) => {}; // OK: TS method bivariance preserved in Flow consumer

declare const mi: MappedI;
mi.m = (x: number) => {}; // OK

// Flow .js methods remain non-writable
declare const fi: FlowI;
fi.m = (x: number) => {}; // ERROR: cannot-write
declare const fo: FlowObj;
fo.m = (x: number) => {}; // ERROR: cannot-write
declare const fc: FlowClass;
fc.m = (x: number) => {}; // ERROR: cannot-write
FlowClass.sm = (x: number) => {}; // ERROR: cannot-write
flowObjLit.m = (x: number) => {}; // ERROR: cannot-write

// Local Flow .js interface/object/class/literal methods remain non-writable
interface LocalFlowI {
  m(x: number): void;
}
declare const lfi: LocalFlowI;
lfi.m = (x: number) => {}; // ERROR: cannot-write
const localFlowLit = { m(x: number): void {} };
localFlowLit.m = (x: number) => {}; // ERROR: cannot-write

// Mixed Flow+TS spreads in a Flow file keep Flow methods non-writable
declare const tsOther: TsOther;
const mixedSpread1 = {...fo, ...tsOther};
mixedSpread1.m = (x: number) => {}; // ERROR: cannot-write
const mixedSpread2 = {...tsOther, ...fo};
mixedSpread2.m = (x: number) => {}; // ERROR: cannot-write
type MixedTypeSpread = {...FlowObj, ...TsOther};
declare const mixedTypeSpread: MixedTypeSpread;
mixedTypeSpread.m = (x: number) => {}; // ERROR: cannot-write

// Readonly<Set<T>> ~> ReadonlySet<T> (including ESNext .d.ts methods merged onto Flow ReadonlySet)
declare const roSet: Readonly<Set<number>>;
const roSetAsReadonlySet: ReadonlySet<number> = roSet; // OK
declare function removeFromSet<TKey, TSet extends ReadonlySet<TKey>>(
  set: TSet,
  key: TKey,
): TSet;
removeFromSet(roSet, 1); // OK
roSet.add = (v: number) => roSet as any; // ERROR: cannot-write
roSet.difference = ((other: any) => new Set()) as any; // ERROR: cannot-write

// Builtin Flow `Pick` over TS DOM interfaces keeps methods covariant (not invariant)
declare function takePickedSW(w: Pick<ServiceWorker, 'postMessage'>): void;
const mockSW = {postMessage: (_msg: any): void => {}};
takePickedSW(mockSW); // OK
declare function takePickedDiv(
  d: Pick<HTMLDivElement, 'hasPointerCapture' | 'releasePointerCapture'>,
): void;
const mockDiv = {
  hasPointerCapture: (_id: number): boolean => false,
  releasePointerCapture: (_id: number): void => {},
};
takePickedDiv(mockDiv); // OK

// Flow read-only fields still reject flowing into mutable Flow fields
declare const flowROField: {readonly m: (x: number) => void};
const flowRWField: {m: (x: number) => void} = flowROField; // ERROR: incompatible-variance
