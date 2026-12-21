// @flow

import type {Named, Runnable} from './implements_types';
import {ConstNamedClassGood, GoodWorker} from './implements';
import CjsWorker from './implements_cjs';
import {Worker as ExportsPropWorker} from './implements_exports_prop';
import DefaultWorker from './implements_default';
import DefaultInlineWorker from './implements_default_inline';
import {DocblockWorker} from './implements_docblock';

const r1: Runnable = new GoodWorker(); // OK
const n1: Named = new GoodWorker(); // OK
const r2: Runnable = new ConstNamedClassGood(); // OK
const r3: Runnable = new CjsWorker(); // OK
const r4: Runnable = new ExportsPropWorker(); // OK
const r5: Runnable = new DefaultWorker(); // OK
const r5b: Runnable = new DefaultInlineWorker(); // OK
const r6: Runnable = new DocblockWorker(); // OK
const bad: Named = new CjsWorker(); // ERROR: CjsWorker does not implement Named
