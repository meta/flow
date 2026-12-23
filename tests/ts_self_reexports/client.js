// JS callers must get argument and result checks, not an unchecked import.
import runDefault, {run, copy, again, viaBridge} from '.';
const ok: string = run(1); // OK
run('bad'); // ERROR
copy('bad'); // ERROR
const bad: number = copy(1); // ERROR
const alias: typeof run = again; // OK
const badAlias: boolean = again(1); // ERROR
runDefault('bad'); // ERROR

// Traversing the bridge in either direction preserves the sibling's signature.
import {back} from './bridge';
const result: number = viaBridge(true); // OK
back(1); // ERROR
const wrong: string = viaBridge(true); // ERROR

// JS still requires an explicit type import.
import type {Key} from '.'; // OK
const key: Key = 'bad'; // ERROR
import {Key as value} from '.'; // ERROR

// A type-only value is available through typeof but cannot be imported at runtime.
import typeof {helperAlias as Helper} from '.'; // OK
declare const helper: Helper;
const valid: string = helper(1); // OK
helper(false); // ERROR
import {helperAlias} from '.'; // ERROR
