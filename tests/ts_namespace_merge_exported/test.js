import type {Formattable, Size} from 'exported';
import {format, Pool} from 'exported';
import type {
  Formattable as LocalFormattable,
  Size as LocalSize,
} from './exporter';
import {format as localFormat, Pool as LocalPool} from './exporter';

declare const f: Formattable;
f[format.custom]() as string;
f[format.custom]() as number; // ERROR
Pool.size as Size;
'' as Size; // ERROR

declare const l: LocalFormattable;
l[localFormat.custom]() as string;
l[localFormat.custom]() as number; // ERROR
LocalPool.size as LocalSize;
'' as LocalSize; // ERROR

import type {Custom} from 'exported';
import {run} from 'exported';
import type {
  Custom as LocalCustom,
  CustomObject as LocalCustomObject,
} from './exporter';
import {CustomClass as LocalCustomClass, run as localRun} from './exporter';

declare const c: Custom<number>;
run(c) as number;
run(c) as string; // ERROR

declare const lc: LocalCustom<number>;
localRun(lc) as number;
localRun(lc) as string; // ERROR
lc[localRun.merged] as number;
lc[localRun.merged] as string; // ERROR

declare const lo: LocalCustomObject<number>;
localRun(lo) as number;
localRun(lo) as string; // ERROR

declare const lk: LocalCustomClass<number>;
localRun(lk) as number;
localRun(lk) as string; // ERROR
LocalCustomClass[localRun.custom] as string;
LocalCustomClass[localRun.custom] as number; // ERROR
