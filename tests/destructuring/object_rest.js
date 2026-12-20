type O1 = { p: number, q: number, ... }
declare const o1: O1;
var {p:p1, ...o1_rest} = o1;
o1_rest as { q: number, ... }; // ok
o1_rest.x = 0; // error: rest result is sealed

type O2 = {p: number, q: number}
declare const o2: O2;
var {p:p2, ...o2_rest} = o2;
o2_rest as {q: number}; // ok
o2_rest.x = 0; // error: rest result is sealed

var o3 = { p: 0, q: 0 };
var {p:p3, ...o3_rest} = o3;
o3_rest as {q: number}; // ok
o3_rest.x = 0; // error: rest result is sealed

type RestChoice =
  | Readonly<{kind: 'a', a: number}>
  | Readonly<{kind: 'b', b: string}>
  | Readonly<{kind: 'c', c: boolean}>;
type RestProps = Readonly<{common: number, ...RestChoice}>;
type InternalRestProps = Readonly<{...RestProps, extra: string}>;

function readRestChoice(
  {common, extra, ...rest}: InternalRestProps,
): number | string | boolean {
  switch (rest.kind) {
    case 'a': return rest.a;
    case 'b': return rest.b;
    case 'c': return rest.c;
  }
}

function checkRestChoice({common, extra, ...rest}: InternalRestProps) {
  switch (rest.kind) {
    case 'a': rest.a as string; break; // error: number
    case 'b': rest.b as boolean; break; // error: string
    case 'c': rest.c as number; break; // error: boolean
  }
}

function repeatRest() {
  let value = {kind: 'a', a: 1};
  while (true) {
    const {...rest} = value;
    value = rest;
  }
}

declare const inter: ({a: 1, b: 1} | number) & {a: 2, b: 2};
var {a, ...inter_rest} = inter;
inter_rest as {b: 2}; // ok: the rest of the member that is an object

function boundedMember<T extends number>(v: T & {a: 1, b: 2}) {
  const {a, ...rest} = v;
  rest.b as 2; // ok: the rest of the member that is an object
}

declare const pair: ({a: 1, b: 1} | number) & {a: 1, b: 1};
var {a: pair_a, ...pair_rest} = pair;
pair_rest.b as string; // error: a member after one that fails still has a rest

class InterA {
  a: number = 1;
}
class InterB extends InterA {
  b: string = 'b';
}
function restClassAB(o: InterA & InterB): string {
  const {a, ...rest} = o;
  return rest.b; // ok
}
function restClassBA(o: InterB & InterA): string {
  const {a, ...rest} = o;
  return rest.b; // ok
}
function restExactClassAB(o: InterA & InterB): {a: number} {
  const {...rest} = o;
  return rest; // error: extra prop `b`
}
function restExactClassBA(o: InterB & InterA): {a: number} {
  const {...rest} = o;
  return rest; // error: extra prop `b`
}
function restFnAndObj(x: (() => void) & {a: number, b: string}): string {
  const {a, ...rest} = x;
  return rest.b; // ok
}
function restGenericOmitInter<
  T extends {a: number, ...},
  U extends {b: string, ...},
>(x: T & U): U {
  const {a, ...rest} = x;
  return rest; // error: omitting `a` invalidates generic `U`
}
function restObjAndGenericOmit<T extends {a: number, ...}>(
  x: {b: string, ...} & T,
): T {
  const {b, ...rest} = x;
  return rest; // error: omitting `b` invalidates generic `T`
}
function restAnyEmpty(x: any & empty, y: empty & any) {
  const {...r1} = x;
  const {...r2} = y;
  r1 as empty; // ok
  r2 as empty; // ok
}
