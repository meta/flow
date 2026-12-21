// @flow

import {ReadonlyFields, roObj} from './readonly';

const inst = new ReadonlyFields();
const a: number = inst.a; // OK
const b: number = inst.b; // OK
inst.a = 1; // ERROR
inst.b = 1; // ERROR
inst.c = 1; // ERROR
inst.uninit = 1; // ERROR
ReadonlyFields.S = 1; // ERROR
inst.notReadonly = 1; // OK

const x: number = roObj.x; // OK
roObj.x = 2; // ERROR
roObj.y = 'no'; // ERROR
roObj.nested = {mutable: 2}; // ERROR
roObj.nested.mutable = 2; // OK
roObj.separateNotReadonly = 3; // OK
