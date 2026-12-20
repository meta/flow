/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {
  makeObject,
  withCustomThis,
  withAnyThis,
  withVoidThis,
} from './this_type_decls';

// 1. Direct ThisType<T> in-file
const direct: {a: number; m(): number} & ThisType<{custom: string}> = {
  a: 1,
  m() {
    const s: string = this.custom; // ok
    const bad = this.a; // error: prop-missing (ThisType overrides contextual obj)
    return s.length;
  },
};

// 2. Cross-file .d.ts ThisType<T>
withCustomThis({
  x: 1,
  m() {
    const s: string = this.custom; // ok
    const bad = this.x; // error: prop-missing
    return s;
  },
});

// 3. Intersection of ThisType<A> & ThisType<B>
const inter: {m(): number} & ThisType<{a: number}> & ThisType<{b: string}> = {
  m() {
    const n: number = this.a; // ok
    const s: string = this.b; // ok
    const bad = this.c; // error: prop-missing
    return n + s.length;
  },
};

// 4. Union of ThisType<A> | ThisType<B>
const unionObj:
  | ({m(): number} & ThisType<{a: number}>)
  | ({m(): number} & ThisType<{a: number; b: string}>) = {
  m() {
    const n: number = this.a; // ok (common to both branches)
    const bad: string = this.b; // error: undefined | string ~> string
    return n;
  },
};

// 5. Enclosing ThisType<T> inherited across nested object literal property init
const outerThisType: {
  nested: {
    m(): string;
  };
} & ThisType<{fromOuter: string}> = {
  nested: {
    m() {
      const s: string = this.fromOuter; // ok
      const bad = this.missing; // error: prop-missing
      return s;
    },
  },
};

// 6. Priority order:
//    P0 (explicit this:) > P1 (contextual method explicit this:) > P2 (ThisType<T>) > P3 (ctx obj)
type PrioritySpec = {
  own: number;
  p0(this: {fromP0: boolean}): boolean;
  p1(this: {fromP1: number}): number;
  p2(): string;
} & ThisType<{fromP2: string}>;

const priorityObj: PrioritySpec = {
  own: 1,
  p0(this: {fromP0: boolean}) {
    return this.fromP0; // ok: P0 wins over P2
  },
  p1() {
    return this.fromP1; // ok: P1 wins over P2
  },
  p2() {
    return this.fromP2; // ok: P2 wins over P3
  },
};

// 7. TypeScript handbook Vue-style makeObject<D, M> with ThisType<D & M>
const vueObj = makeObject({
  data: {x: 0, y: 0},
  methods: {
    moveBy(dx: number, dy: number) {
      this.x += dx; // ok (from D)
      this.y += dy; // ok (from D)
    },
    reset() {
      this.moveBy(-this.x, -this.y); // ok (from M & D!)
      this.nope; // error: prop-missing
    },
  },
});

// 8. ThisType<any> and ThisType<void>
withAnyThis({
  x: 1,
  m() {
    return this.anything.goes; // ok
  },
});

withVoidThis({
  x: 1,
  m() {
    this.x; // error: cannot get x on undefined
  },
});

// 9. ThisType<Readonly<M>> invalidates EvalT cache when substituting M
type ReadonlyDesc<M> = {methods: M & ThisType<Readonly<M>>};
declare function makeRO<M>(d: ReadonlyDesc<M>): M;
makeRO({
  methods: {
    x: 1,
    m() {
      const n: number = this.x; // ok
      this.x = 2; // error: cannot-write on Readonly<M>
    },
  },
});

// 10. ThisType<D> does not taint sibling contextual typing
declare function id<T>(x: T): T;
declare function makeWithSibling<D>(desc: {
  data: D;
  methods: {m(x: number): void} & ThisType<D>;
}): void;
makeWithSibling({
  data: {cb: (a: number) => a},
  methods: id({
    m(x) {
      const n: number = x; // ok: x gets contextual type `number`
    },
  }),
});

// 11. Unbinding `this`-using object methods in .ts preserves receiver soundness
const tsObj = {
  x: 1,
  m(): number {
    return this.x;
  },
  noThis() {
    return 42;
  },
};
tsObj.m() satisfies number; // ok
const tsUnbound = tsObj.m;
tsUnbound(); // error: standalone call missing receiver
tsObj.m satisfies () => number; // error: receiver incompatible with unknown
const tsNoThis = tsObj.noThis;
tsNoThis() satisfies number; // ok
const vueMove = vueObj.moveBy;
vueMove(1, 2); // error: standalone call missing receiver
