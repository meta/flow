// @flow

import type {
  BaseTag,
  Bounded,
  Box,
  Frag,
  Handle,
  Label,
  LocalOpaque, // ERROR: LocalOpaque is not exported
  Tag,
  Token,
  UserID,
} from './opaque';
import {makeBox, makeLabel, makeUserID} from './opaque';
import type {CjsOpaque} from './cjs_provider';
import type {DocOpaque} from './opaque_docblock';

// Unbounded opaque with impl is nominal outside its defining file
const uid: UserID = makeUserID('u1'); // OK
const badUid: UserID = 'u1'; // ERROR
const badUnwrap: string = uid; // ERROR

// Upper-bounded opaque with impl
const lbl: Label = makeLabel('hi'); // OK
const lblStr: string = lbl; // OK
const badLbl: Label = 'hi'; // ERROR

// Lower + upper bounded opaque with impl
const t1: Tag = 'a'; // OK (lower bound)
const t2: Tag = 'b'; // ERROR ('b' is only in impl, not lower bound)
const tStr: string = t1; // OK (upper bound)

// Ambient opaque with upper bound
declare const frag: Frag;
frag as BaseTag; // OK
frag as number; // ERROR
type IsInterface<T> = T extends interface {} ? 'yes' : 'no';
'no' as IsInterface<Frag>; // OK
'yes' as IsInterface<Frag>; // ERROR

// Ambient unbounded and bounded
declare const tok: Token;
1 as Token; // ERROR
tok as string; // ERROR
declare const bnd: Bounded;
'a' as Bounded; // OK
'b' as Bounded; // ERROR
bnd as string; // OK

// Generic opaque
const box: Box<number> = makeBox([1, 2]); // OK
box as ReadonlyArray<number>; // OK
box as Array<number>; // ERROR
[1] as Box<number>; // ERROR

declare const h: Handle<'k'>;
h as {readonly key: 'k', readonly val: number | string}; // OK
declare const badH: Handle<number>; // ERROR

// CommonJS and docblock opaque exports
declare const cjsO: CjsOpaque;
cjsO as string; // OK
'x' as CjsOpaque; // ERROR

declare const docO: DocOpaque;
docO as string; // OK
'x' as DocOpaque; // ERROR
