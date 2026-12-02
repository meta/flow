// @flow
import type {N, M, E3} from './shadow';
import {e1, e2} from './shadow';
import {f} from './body';

'' as N.T; // ok
1 as N.T; // error: number ~> string
({r: ''}) as M.T; // ok
1 as M.T; // error
e1(1, ''); // ok
e1(1, 1); // error
e2(1, 1); // error
declare const e3: E3;
e3(1, 1); // error
f(1, '') as string; // ok
f(1, 1); // error
import {Derived} from './shadow';
import type {FmT} from './shadow';
new Derived().b as string; // ok
new Derived().b as number; // error
'' as FmT; // ok
1 as FmT; // error
import {arr} from './expando';
arr as Array<string>; // ok
arr as Array<number>; // error
