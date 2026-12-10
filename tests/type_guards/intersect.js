function test1() {
  declare function isAorB(x: 'a'|'b'|'c'): x is 'a' | 'b';

  declare const x: 'a'|'c';
  if (isAorB(x)) {
    x as 'a'; // okay
    x as 'b'; // error 'a' ~> 'b'
    x as 'c'; // error 'a' ~> 'c'
  }
}

function test2() {
  declare function isBorC(
    x: unknown
  ): implies x is Exclude<'a' | 'b' | 'c', 'a'>; // x is 'b' | 'c'

  declare const x: 'a' | 'c';
  if (isBorC(x)) {
    x as 'b'; // error 'c' ~> 'b'
    x as 'c'; // okay
  }
}

function test4() {
  type AllTypes = {
      A: null,
      B: null,
      C: null,
  };
  type AllClasses = KA | KB | KC;

  type KA = K<'A'>;
  type KB = K<'B'>;
  type KC = K<'C'>;

  class S<X extends keyof AllTypes> {}
  class K<X extends keyof AllTypes>  extends S<X> {}

  declare function isBorC(x: ?AllClasses): implies x is KB | KC;

  declare const x: AllClasses;
  if (isBorC(x)) {
    x as KB; // error KC ~> KB
    x as KB | KC; // okay
  }
}

function test_renders() {
  // Test that type guards properly filter out `renders` types from unions
  declare class C {}
  declare component Component();
  declare opaque type T: string | C;

  declare const x: T | renders Component;
  declare function isT(node: unknown): implies node is string | C;

  if (isT(x)) {
    x as T; // okay - renders type should be filtered out
  }

  if (typeof x === 'string' || x instanceof C) {
    x as T; // okay
  }
}

function test_intersection_opaque_bound() {
  declare class FbtClass {
    toJSON(): string;
  }
  declare opaque type MixedEl: {...};
  declare opaque type FbtResult: FbtClass & MixedEl;
  declare opaque type FbtString: FbtResult;
  declare component Badge();

  type Textish = string | number | FbtString | FbtResult;
  declare function isTextish(x: unknown): x is Textish;
  declare function isFbt(x: unknown): x is FbtResult;
  declare function isMixedEl(x: unknown): x is MixedEl;

  // `renders` and unrelated object types are pruned against an intersection-bounded opaque type
  declare const a: Textish | renders Badge;
  if (isTextish(a)) {
    a as Textish; // okay
  }

  declare const b: Textish | renders? Badge;
  if (isTextish(b)) {
    b as Textish; // okay
  }

  declare const c: Textish | {[key: string]: Textish};
  if (isTextish(c)) {
    c as Textish; // okay
  }

  // `FbtResult <: MixedEl` is preserved in both directions (must not prune to `empty`)
  declare const el: MixedEl;
  if (isFbt(el)) {
    el as FbtResult; // okay
    el as empty; // error: FbtResult ~> empty
  }

  declare const d: FbtResult | string;
  if (isMixedEl(d)) {
    d as FbtResult; // okay
    d as empty; // error: FbtResult ~> empty
  }

  // Intersections of a class/function/array with an object keep their runtime kind
  declare const fnOrStr: ((() => void) & {tag: number}) | string;
  declare function isTaggedFn(x: unknown): x is (() => void) & {tag: number};
  if (isTaggedFn(fnOrStr)) {
    fnOrStr as (() => void) & {tag: number}; // okay
    fnOrStr as empty; // error
  }

  declare const arrOrStr: (Array<number> & {tag: number}) | string;
  declare function isTaggedArr(x: unknown): x is Array<number> & {tag: number};
  if (isTaggedArr(arrOrStr)) {
    arrOrStr as Array<number> & {tag: number}; // okay
    arrOrStr as empty; // error
  }

  // Nested `props_differ` preserves `FbtResult <: MixedEl`
  declare const p: {v: MixedEl};
  declare function isPFbt(x: unknown): x is {v: FbtResult};
  if (isPFbt(p)) {
    p as {v: FbtResult}; // okay
    p as empty; // error
  }

  // Branded primitives and subclass-with-mixin intersections are not falsely pruned
  type UserId = string & {__brand: 'UserId'};
  declare function isDefined<T>(x: ?T): x is T;
  declare function isString(x: unknown): x is string;
  declare function isFoo(x: unknown): x is 'foo';
  declare function isNumber(x: unknown): x is number;

  declare const u1: ?UserId;
  if (isDefined(u1)) {
    u1 as UserId; // okay
    u1 as empty; // error: UserId ~> empty
  }
  declare const u2: UserId | number;
  if (isString(u2)) {
    u2 as UserId; // okay
    u2 as empty; // error
  }
  if (isNumber(u2)) {
    u2 as number; // okay: UserId pruned against number
  }
  declare const u3: UserId;
  if (isFoo(u3)) {
    u3 as empty; // error: UserId & 'foo' not pruned to empty
  }

  declare class Base { a: number }
  declare class Sub extends Base { b: string }
  declare class CallableSub extends Base { (): void }
  declare function isBase(x: unknown): x is Base;
  declare function isSub(x: unknown): x is Sub;

  declare const baseMixin: Base & {x: number, ...};
  if (isSub(baseMixin)) {
    baseMixin as empty; // error: Sub & Base & {x: number, ...} is inhabited
  }
  declare const callable: (CallableSub & (() => void)) | number;
  if (isBase(callable)) {
    callable as CallableSub; // okay
    callable as empty; // error
  }

  // Callable subclass intersection vs base class + object mixin
  type BaseExtra = Base & {extra: string, ...};
  declare function isBaseExtra(x: unknown): x is BaseExtra;
  declare const callableOnly: CallableSub & (() => void);
  if (isBaseExtra(callableOnly)) {
    callableOnly as empty; // error: inhabited by CallableSub with `extra`
  }

  // Generic / unknown + object brand/mixin must not be falsely pruned
  function genericMixin<T>(
    x: T & {a: number, ...},
    y: T & {__brand: 'Id'},
    z: T & ?{a: number, ...},
  ) {
    declare function isFn(v: unknown): v is () => void;
    declare function isNull(v: unknown): v is null;
    if (isBase(x)) {
      x as empty; // error: T could be Base
    }
    if (isFn(x)) {
      x as empty; // error: T could be () => void
    }
    if (isString(y)) {
      y as empty; // error: T could be string
    }
    if (isNull(z)) {
      z as empty; // error: ?{a: number, ...} allows null
    }
  }
}
