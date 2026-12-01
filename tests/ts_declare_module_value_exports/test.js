import {f, c, K} from 'base';
import type {I} from 'base';
f() as number;
f() as string; // ERROR
c as string;
new K().k() as boolean;
declare const i: I;
i.i as number;
i.i as string; // ERROR

import {base} from 'star-as';
base.f() as number;
base.f() as string; // ERROR

import {f as f2, renamed} from 'named-from';
import type {I as I2} from 'named-from';
f2() as number;
renamed as string;
renamed as number; // ERROR
declare const i2: I2;
i2.i as number;

import {g, h, notExported} from 'local'; // ERROR
g() as boolean;
h() as boolean;
h() as string; // ERROR
