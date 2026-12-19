// Basic methods, mutual calls, and void methods
const basic = {
  x: 1,
  m(): number {
    return this.x;
  },
  inc() {
    this.x += 1; // ok: void return needs no annotation, mutable x is number
  },
  unannot() {
    return this.x; // error: missing-local-annot (matches class methods)
  },
};
basic.m() as number; // ok
basic.m() as string; // error: number ~> string
basic.inc(); // ok

const mutual = {
  x: 1,
  a(): number {
    return this.b() + 1;
  },
  b(): number {
    return this.x;
  },
};
mutual.a() as number; // ok
mutual.a() as string; // error: number ~> string

// Spread properties visible on `this`
const base = {a: 1, b: 'hi'};
const spreadObj = {
  ...base,
  c: true,
  m(): string {
    this.a as number; // ok
    this.b as string; // ok
    this.c as boolean; // ok
    return this.b;
  },
};
spreadObj.m() as string; // ok

// Getters and setters
const withAccessors = {
  _x: 1,
  get x(): number {
    return this._x;
  },
  set x(v: number) {
    this._x = v;
  },
};
withAccessors.x as number; // ok
withAccessors.x as string; // error: number ~> string

// Object literal inside a class: methods bind inner object `this`, arrows inherit class `this`
class OuterClass {
  outerProp: string = 'hello';
  make(): void {
    const inner = {
      innerProp: 42,
      m(): number {
        return this.innerProp;
      },
      a: () => this.outerProp,
      nestedArrow(): () => number {
        return () => this.innerProp;
      },
      badM(): unknown {
        return this.outerProp; // error: prop-missing
      },
    };
    inner.m() as number; // ok
    inner.a() as string; // ok
    inner.nestedArrow()() as number; // ok
  }
}

// Nested object literals each bind their own `this`
const outer = {
  a: 1,
  m(): string {
    return this.nested.innerVal;
  },
  nested: {
    innerVal: 'x',
    m(): unknown {
      this.innerVal as string; // ok
      return this.a; // error: prop-missing
    },
  },
};
outer.m() as string; // ok

// Computed method key evaluates in outer `this` scope, body in object `this` scope
class WithComputedKey {
  key: 'foo' = 'foo';
  make(): interface {x: number, foo(): number} {
    return {
      x: 42,
      [this.key](): number {
        return this.x;
      },
    };
  }
}
new WithComputedKey().make().foo() as number; // ok

// Refinements on `this.x`
const withRefinement = {
  x: null as ?number,
  m(): number {
    if (this.x != null) {
      return this.x; // ok
    }
    return 0;
  },
};

// Object.freeze and `as const` give read-only `this`
const frozenObj = Object.freeze({
  x: 1,
  m(): number {
    this.x = 2; // error: cannot-write
    return this.x;
  },
});
frozenObj.m() as number; // ok
const frozenUnbound = frozenObj.m;
frozenUnbound(); // error: standalone call missing receiver

const asConstObj = {
  x: 1,
  m(): number {
    this.x = 2; // error: cannot-write
    return this.x;
  },
} as const;
asConstObj.m() as number; // ok
const asConstUnbound = asConstObj.m;
asConstUnbound(); // error: standalone call missing receiver

// `super` inside object methods remains disallowed
const withSuper = {
  m() {
    super.toString(); // error: object-this-reference
  },
};

// Receiver soundness for `this`-using methods (matches class methods)
const soundMethods = {
  x: 1,
  m(): number {
    return this.x;
  },
  noThis() {
    return 42;
  },
};
soundMethods.m() as number; // ok
soundMethods.m.call(soundMethods) as number; // ok
soundMethods.m.call({}); // error: missing `x` and invalid-this-arg
const unboundMethod = soundMethods.m;
unboundMethod(); // error: standalone call missing receiver
const fnTypedMethod: () => number = soundMethods.m; // error: receiver incompatible with unknown
const objTypedMethod: {m(): number, ...} = soundMethods; // error: object type method allows unbinding
const ifaceTypedMethod: interface {m(): number} = soundMethods; // ok
const reboundMethod = {m: soundMethods.m};
reboundMethod.m(); // error: missing `x`
const okUnboundNoThis = soundMethods.noThis;
okUnboundNoThis() as number; // ok
const okFnNoThis: () => number = soundMethods.noThis; // ok

// Destructuring `this` inside a method preserves soundness; `.call(this)` passes
const selfCalls = {
  x: 1,
  getX(): number {
    return this.x;
  },
  badDestructure(): number {
    const {getX} = this;
    return getX(); // error: standalone call missing receiver
  },
  goodCall(): number {
    return this.getX.call(this); // ok
  },
};
selfCalls.goodCall() as number; // ok

// Nested `this is T` in parameter type annotations does not count as using `this`
const nestedTypeGuard = {
  x: 1,
  noThis(x: interface {check(): this is {a: 1}}): boolean {
    return false;
  },
};
const unboundNestedTG = nestedTypeGuard.noThis;
declare const nestedTGArg: interface {check(): this is {a: 1}};
unboundNestedTG(nestedTGArg); // ok

// Type-position `this` inside an object method produces clean illegal-this
const illegalThisType = {
  takeC(c: this): number {
    return c;
  },
};
