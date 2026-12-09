import {ExportedNumericClass} from './export_class';

const c = new ExportedNumericClass();
c[0] as number; // OK
c[1.5] as string; // OK
ExportedNumericClass[0] as boolean; // OK
c[2]() as number; // OK
c[3] as string; // OK
c[3] = 'ok'; // OK
c[4] as number; // OK

c[0] as empty; // ERROR
c[1.5] as empty; // ERROR
ExportedNumericClass[0] as empty; // ERROR
c[2]() as empty; // ERROR
c[3] as empty; // ERROR
c[4] = 5; // ERROR: read-only
