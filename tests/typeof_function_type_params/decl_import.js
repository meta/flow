// @flow

import {C, Record, w} from './decl';
import type {Handlers, Rest} from './decl';

declare const c: C<number>;
c.m(1, 2); // ok
c.m(1, 'a'); // error

declare const handlers: Handlers<'a' | 'b'>;
handlers.a?.({type: 'a'}); // ok
handlers.a?.({type: 'b'}); // error
declare const record: Record<{}>;
record.withMutations(r => r) as Record<{}>; // ok

declare const rest: Rest<(v: string, n: number) => boolean>;
rest(1) as boolean; // ok
rest('') as boolean; // error

w(1, 2); // error
