// @flow
import type {GetterName, HasG} from './lib';

const a: HasG<{a: 1}> = 0; // tsc: ok, `{a: 1}` has none of the weak type's properties
const b: HasG<{}> = 1; // tsc: ok
const c: HasG<{a: 1, g: 'x'}> = 1; // tsc: ok

// `G` has no candidate in either case, so it is its constraint `string`.
const d: GetterName<{}> = 'get:x'; // tsc: ok
declare const e: GetterName<{readonly field: 'f'}>;
e as empty; // tsc: ok, `GetterName<{readonly field: 'f'}>` is `never`
