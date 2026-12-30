import {TsBase, TsSub} from './ts_class';
import type {Connection, SubIface, TsDict} from './ts_iface';
import {_method, _prop} from './ts_cjs';
import {FlowExported} from './flow_class';

// TS class own, inherited, and static underscore properties accessed from Flow .js:
const base = new TsBase();
base._prop as number; // ok
base._method() as string; // ok
TsBase._sprop as number; // ok
TsBase._smethod() as string; // ok

const sub = new TsSub();
sub._prop as number; // ok
sub._method() as string; // ok
TsSub._sprop as number; // ok
TsSub._smethod() as string; // ok
sub._prop as string; // error: number ~> string

// TS .d.cts inherited interface property, indexed access, and sliced utility type:
declare const s: SubIface;
s._zod.def as string; // ok
s['_zod'].def as string; // ok
type SubDef = SubIface['_zod']['def'];
'ok' as SubDef; // ok
1 as SubDef; // error: number ~> string

declare const partialS: Partial<SubIface>;
partialS._zod as ?{def: string}; // ok

// TS declare class underscore property:
declare const conn: Connection;
conn._closedCallback(); // ok

// TS interface with index signature accessed/written with underscore key:
declare const dict: TsDict;
dict['_foo'] as number; // ok
dict['_foo'] = 1; // ok
dict['_foo'] = 'bad'; // error: string ~> number

// CJS export = instance from .d.ts keeps underscore-prefixed named exports:
_prop as number; // ok
_method() as string; // ok

// Match expression on TS instance with inherited underscore property:
const matchedDef: string = match (s) {
  {_zod: {const def}, ...} => def,
};

// Flow .js classes remain munged:
new FlowExported()._secret; // error: munged in Flow .js
class FlowLocalBase {
  _x: number = 1;
}
class FlowLocalSub extends FlowLocalBase {}
new FlowLocalSub()._x; // error: inherited munged property in Flow .js
