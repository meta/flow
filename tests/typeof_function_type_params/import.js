// @flow

import {f1, f2, f3, f5, f6, f7, f9, f10, f11} from './local';
import type {Handler, F4} from './local';

declare const h: Handler<number>;
h(1, 2); // ok
h(1, 'a'); // error
f1(1, 2); // ok
f1(1, 'a'); // error
f2({f: 1}) as number; // ok
f2({f: 1}) as string; // error
f3(1, y => {
  y as number; // ok
  y as string; // error
});
declare const f4: F4;
f4(1, 2) as Array<number>; // ok
f4(1, 'a'); // error
f5({v: 1}, 2) as number; // ok
f5({v: 1}, 'a') as number; // error
f6('', t => {
  t as string; // ok
  t as boolean; // error
});
f7 as (this: number, s: string) => void; // ok
f7 as (this: string, s: string) => void; // error
f9<string>('a', 1); // error
f10(1, function (this: number, x: string) {}); // ok
f10(1, function (this: string, x: string) {}); // error
f11(1, <U extends number>(u: U): U => u); // ok
f11(1, <U extends string>(u: U): U => u); // error
