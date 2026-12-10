// @flow

import def, {
  exportedVar,
  exportedFn,
  exportedAliasFn,
  ExportedClass,
} from './esm_provider';

const v1: number | string = exportedVar; // OK
const v2: number = exportedVar; // ERROR

const f1: string = exportedFn(1); // OK
exportedFn('bad'); // ERROR

const f2: number = exportedAliasFn(1, 2); // OK
exportedAliasFn('bad', 2); // ERROR

const inst = new ExportedClass();
const cf1: number | string = inst.field; // OK
const cf2: number = inst.field; // ERROR
const cm1: boolean = inst.method(1); // OK
inst.method('bad'); // ERROR

const d1: number | string = def.value; // OK
const d2: number = def.value; // ERROR
