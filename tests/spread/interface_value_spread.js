interface Counter {
  count: number;
  incr(): number;
}
declare const c: Counter;

const o = {...c}; // ok
o.count as number; // ok
o.incr() as number; // ok: a spread includes every member of the interface
o as {count: number, ...}; // ok
o as {count: number}; // error: the spread of an interface is inexact

({...c, count: 1}).count as number; // ok
({label: 'a', ...c}); // error: the interface may have a `label` property that overwrites it

interface Named extends Counter {
  name: string;
}
declare const n: Named;
({...n}).name as string; // ok
({...n}).count as number; // ok: inherited members are spread too

declare class Impl {
  count: number;
  incr(): number;
}
declare const i: Impl;
({...i}).count as number; // ok
({...i}).incr; // error: a spread of a class instance copies only its own properties
