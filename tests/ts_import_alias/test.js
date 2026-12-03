// @flow

import {exportedValue, ExportedC, timeout, Inner, finished, ExportedInner} from './aliases';
import type {ExportedT, ExportedShape} from './aliases';

exportedValue as string;
timeout as number;
Inner.value as string;
finished.__promisify__ as string;
const c: ExportedC = new ExportedC();
c.x as number;
const t: ExportedT = 1;
const inner: Inner.T = 1;
const shape: ExportedShape = {a: 1};
ExportedInner.value as string;
const exportedInner: ExportedInner.T = 1;

exportedValue as number; // ERROR
const badT: ExportedT = 's'; // ERROR
const badShape: ExportedShape = {a: 's'}; // ERROR
const badInner: ExportedInner.T = 's'; // ERROR
