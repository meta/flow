// Explicit `this:` parameter always wins over contextual & object self-type
const withExplicitThis = {
  x: 1,
  m(this: {y: string}) {
    return this.y;
  },
  f: function (this: {z: boolean}) {
    return this.z;
  },
};
withExplicitThis.m(); // error: receiver incompatible with {y: string}
withExplicitThis.f(); // error: receiver incompatible with {z: boolean}

// Contextual interface type (unannotated method infers return cleanly)
interface Counter {
  count: number;
  inc(): number;
}
const ctxIface: Counter = {
  count: 0,
  inc() {
    this.count += 1;
    return this.count;
  },
};
ctxIface.inc() as number; // ok

// Nullable / optional contextual type strips null/void via NonNullable<C>
const ctxNullable: ?Counter = {
  count: 0,
  inc() {
    return this.count;
  },
};

// Contextual `any`
const ctxAny: any = {
  x: 1,
  m() {
    return this.anything; // ok: this is any
  },
};

// Contextual `unknown`
const ctxUnknown: unknown = {
  x: 1,
  m() {
    return this.x; // error: x missing in unknown
  },
};

// Contextual empty inexact object
const ctxEmptyObj: {...} = {
  x: 1,
  m() {
    return this.x; // error: x missing in {...}
  },
};

// Contextual explicit `this:` on method takes priority over contextual object type
type WithCtxExplicitThis = {
  x: number,
  m(this: {z: boolean}): boolean,
};
const ctxExplicit: WithCtxExplicitThis = {
  x: 1,
  m() {
    return this.z; // ok: this is {z: boolean}
  },
};

type WithCtxUnknownThis = {
  x: number,
  m(this: unknown): void,
};
const ctxUnknownThis: WithCtxUnknownThis = {
  x: 1,
  m() {
    this.x; // error: x missing in unknown
  },
};

// Generic identity and constrained calls
function id<T>(x: T): T {
  return x;
}
const idObj = id({
  x: 1,
  m(): number {
    const u = this.m;
    u(); // error: standalone call missing receiver
    this.x = 2; // ok: x is widened to number
    return this.x;
  },
});
idObj.m() as number; // ok
idObj.m() as string; // error: number ~> string

const idWithHint: interface {x: number, m(): number} = id({
  x: 1,
  m() {
    return this.x;
  },
}); // ok

const idWithObjHintErr: {x: number, m(): number} = id({
  x: 1,
  m() {
    return this.x;
  },
}); // error: object type method allows unbinding (`this: unknown`)

function constrained<T extends {a: number, ...}>(x: T): T {
  return x;
}
const constrainedObj = constrained({
  a: 1,
  b: 'hi',
  m(): number {
    return this.a + this.b.length;
  },
});
constrainedObj.m() as number; // ok
constrainedObj.m() as string; // error: number ~> string
