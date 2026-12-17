// @flow
import type {OptOver, ObjOpt} from './defs';

// Consuming TS overloaded optional methods from Flow .js
declare const oo: OptOver;
const r1: number | void = oo.m?.('a');
const r2: string | void = oo.m?.(1);
oo.m('a'); // ERROR: unnarrowed

declare const obj: ObjOpt;
const o1: number | void = obj.m?.('a');
const o2: string | void = obj.m?.(1);
obj.m('a'); // ERROR: unnarrowed

// Flow .js duplicate methods in object type: last wins (unaffected)
type FlowDup = {
  m(x: number): number,
  m(x: string): string,
};
declare const fd: FlowDup;
const s: string = fd.m('hi');
const n: number = fd.m(1); // ERROR: last wins in Flow .js

// Flow .js optional shorthand methods remain unsupported syntax
interface BadFlowI {
  m?(x: number): void; // ERROR: unsupported-syntax
}
type BadFlowO = {
  m?(x: number): void, // ERROR: unsupported-syntax
};

import {FlowDeclClsCtor, FlowDeclClsCompOptCtor} from 'flow-ambient-mod';

new FlowDeclClsCtor('a');
new FlowDeclClsCtor(); // ERROR: constructor not clobbered by computed [KEY_CTOR]?

new FlowDeclClsCompOptCtor();
new FlowDeclClsCompOptCtor(1); // ERROR: computed [KEY_CTOR]? is not a constructor; default 0-arg ctor applies

// Flow non-writable method spread unions preserve read-only polarity & covariance
type FlowMethodSpread = {...{m(): number}, ...{m?: string}};
declare const fms: FlowMethodSpread;
fms.m = 'oops'; // ERROR: cannot-write
type FlowMethodCov1 = {...{m(): 1}, ...{m?: () => 1}};
type FlowMethodCov2 = {...{m(): number}, ...{m?: () => number}};
declare const fmc1: FlowMethodCov1;
const fmc2: FlowMethodCov2 = fmc1;
