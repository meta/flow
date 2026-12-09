import {ExportedClass} from './export_class';

const c = new ExportedClass('ok');
new ExportedClass(42); // ERROR

c['1prop'] as number; // OK
c['some-value'] as null; // OK
ExportedClass['static-prop'] as string; // OK
c['foo-bar'](1) as boolean; // OK
ExportedClass['static-meth']() as number; // OK
c.acc as string; // OK
c.acc = 'ok'; // OK

c['1prop'] as empty; // ERROR
c['some-value'] as empty; // ERROR
ExportedClass['static-prop'] as empty; // ERROR
c['foo-bar'](1) as empty; // ERROR
ExportedClass['static-meth']() as empty; // ERROR
c.acc as empty; // ERROR
c.acc = 1; // ERROR
