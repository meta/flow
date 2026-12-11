import type { Op, KeyA, KeyB } from './defs';
import { op } from './defs';

const obj = {[op]: 'abc'};

obj as Readonly<{[key: Op]: string}>;
obj as {[key: Op]: string};

obj as {[key: string]: string}; // error invariant position
obj as {['special']: string}; // error Op is opaque - no knowledge of specific value

// Union of opaque literal-bounded keys preserves nominal identity and detects overwrites
declare const kab: KeyA | KeyB;
const obj_ab: {[key: KeyA | KeyB]: number} = {[kab]: 1}; // ok
const bad_overwrite = {a: 'hello', [kab]: 42}; // error: potential overwrite
