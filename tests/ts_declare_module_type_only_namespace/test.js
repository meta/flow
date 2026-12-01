import type {Runtime} from 'node:inspector';
import type {Runtime as Reexported} from 'inspector';
import {created} from 'node:inspector/promises';

declare const a: Runtime.Created;
a.id as number;
a.id as string; // ERROR

declare const b: Reexported.Created;
b.id as string; // ERROR

created().id as number;
created().id as string; // ERROR
