const e: BufferEncoding = 'utf8';
const bad: BufferEncoding = 'nope'; // ERROR

declare const u: UsesLocal;
u.local as number;
u.local as string; // ERROR

declare const foo: NodeJS.Foo;
foo.x as number;
foo.y as string;
foo.y as number; // ERROR

globalValue as BufferEncoding;

import {f} from 'node:buffer';
f() as BufferEncoding;
f() as number; // ERROR

Local; // ERROR
