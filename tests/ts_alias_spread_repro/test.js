// @flow
import type {SerializedEmojiNode, SerializedTextNode} from './lib';

declare const emoji: SerializedEmojiNode;
const text: SerializedTextNode = emoji; // tsc: ok
const emoji2: SerializedEmojiNode = text; // tsc: error

import type {Callback, Fn, Box, Maybe, WithId, KeyOrNull, Wrapped, Chain, CallbackAlias, Store, Pair} from './lib';
import {spreadArgs, unwrap, withIdOf} from './lib';

declare const cb: Callback<string>;
const cb2: Callback<string | number> = cb; // tsc: error
const cb3: Callback<'a'> = cb; // tsc: ok
declare const fn: Fn<string>;
const fn2: Fn<string | number> = fn; // tsc: error
const fn3: Fn<'a'> = fn; // tsc: ok
declare const box: Box<string>;
const box2: Box<string | number> = box; // tsc: ok
const box3: Box<number> = box; // tsc: error
declare const m: Maybe<string>;
const m2: Maybe<string | number> = m; // tsc: ok
const m3: Maybe<number> = m; // tsc: error
declare const w: WithId<{readonly a: string}>;
const w2: WithId<{readonly a: string | number}> = w; // tsc: ok
const w3: WithId<{readonly a: number}> = w; // tsc: error
declare const k: KeyOrNull<{a: string}>;
const k2: KeyOrNull<{a: string, b: string}> = k; // tsc: ok; known gap: the polarity checker takes `keyof T` to be covariant in `T`
declare const wr: Wrapped<{className: string}, SerializedTextNode>;
const wr2: Wrapped<{text: string}, {type: string}> = wr; // tsc: ok
const sa: [{className: string}, SerializedTextNode] = spreadArgs(emoji); // tsc: ok
const u: string = unwrap(m); // tsc: ok
const wi: string = withIdOf(w).a; // tsc: ok
declare const chain: Chain<string>;
const chain2: Chain<number> = chain; // tsc: error
declare const cba: CallbackAlias<string>;
const cba2: CallbackAlias<string | number> = cba; // tsc: error; known gap: `Callback` is taken to be covariant in `CallbackAlias`
declare const st: Store<string>;
const st2: Store<string | number> = st; // tsc: ok
declare const p: Pair<string>;
const p2: Pair<string | number> = p; // tsc: ok

import type {Fork, Ping, Pong} from './lib';

declare const fork: Fork<string>;
const fork2: Fork<string> = fork; // tsc: ok
declare const ping: Ping<string>;
const ping2: Ping<string | number> = ping; // tsc: error
declare const pong: Pong<string>;
const pong2: Pong<string | number> = pong; // tsc: error; known gap: `Ping` is taken to be covariant in `Pong`

import type {Atom, Model} from './lib';
import {atom, model} from './lib';

const atom0: Atom<number> = atom(0); // tsc: ok
const model0: Model<number, string> = model(0, ''); // tsc: ok
const model1: Model<string, string> = model(0, ''); // tsc: error

import {withX} from './lib';

declare function Comp(p: {a: string, b: number}): void;
const WithX = withX(Comp, ['a']);
WithX({b: 1}); // tsc: ok
WithX({}); // tsc: error
