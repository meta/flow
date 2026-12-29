declare var maybeNumber: ?number;
declare var numOrStr: number | string;
class C {}
declare var cOrNum: C | number;
declare function isNum(x: unknown): x is number;

function whileLoop() {
  let x;
  while ((x = maybeNumber) != null) {
    x as number; // ok
  }
  x as null | void; // ok
}

function ifStatement() {
  let x;
  if ((x = maybeNumber) != null) {
    x as number; // ok
  } else {
    x as null | void; // ok
    x as number; // error
  }
}

function earlyReturn() {
  let x;
  if ((x = maybeNumber) == null) {
    return;
  }
  x as number; // ok
}

function strictNull() {
  let x;
  if (null !== (x = maybeNumber)) {
    x as number | void; // ok
    x as number; // error
  }
}

function typeofTest() {
  let x;
  if (typeof (x = numOrStr) === 'number') {
    x as number; // ok
  } else {
    x as string; // ok
  }
}

function instanceofTest() {
  let x;
  if ((x = cOrNum) instanceof C) {
    x as C; // ok
  } else {
    x as number; // ok
  }
}

function typeGuard() {
  let x;
  if (isNum((x = numOrStr))) {
    x as number; // ok
  }
}

function logicalAssignment(y: ?number) {
  if ((y ??= maybeNumber) != null) {
    y as number; // ok
  }
}

function member(o: {p: ?number}) {
  if ((o.p = maybeNumber) != null) {
    o.p as number; // ok
  }
  if ((o.p = maybeNumber)) {
    o.p as number; // ok
  }
}

function reassignedInLoop() {
  let x;
  while ((x = maybeNumber) != null) {
    x as number; // ok
    x = maybeNumber;
    x as number; // error
  }
}

function reassignedAfterTest() {
  let x;
  if ((x = maybeNumber) != null) {
    x = maybeNumber;
    x as number; // error
  }
}

type AB = {kind: 'a', a: number} | {kind: 'b', b: string};
declare var ab: AB;

function sentinel() {
  let x;
  if ((x = ab).kind === 'a') {
    x.a as number; // ok
  } else {
    x.b as string; // ok
  }
}

function computedKey(o: {[key: string]: ?number}, n: ?number) {
  let k = 'a';
  if ((o[k] = ((k = 'b'), n)) != null) {
    o[k] as number; // error
  }
}

function computedKeyNeverReassigned(o: {[key: string]: {p: ?number}}, k: string) {
  if ((o[k].p = maybeNumber) != null) {
    o[k].p as number; // ok
  }
}

function computedKeyChangedInRhs(o: {[key: string]: {p: ?number}}) {
  let k = 'a';
  if ((o[k].p = ((k = 'b'), maybeNumber)) != null) {
    o[k].p as number; // error
  }
}

function eqAssignmentOnRight() {
  let x: 'hi' | 'bye' = 'hi';
  let y: 'hi' = 'hi';
  function g(): 'hi' {
    x = 'bye';
    return 'hi';
  }
  if (x === (y = g())) {
    x as 'hi'; // error
  }
}
