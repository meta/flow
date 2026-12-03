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
