// Primitive value patterns
{
  declare const x: 1 | -2 | 3n | 's' | false | null;

  const e = match (x) {
    1 => 0,
    false => 0,
    3n => 0,
    null => 0,
    const test => test as empty, // ERROR: `-2 | 's'`
  };
}

// Negative bigint patterns refine distinctly from positive
{
  declare const x: -3n | 3n;

  const e1 = match (x) {
    -3n => 0,
    const test => test as 3n, // OK: only `3n` remains after removing `-3n`
  };

  const e2 = match (x) {
    -3n => 0,
    const test => test as empty, // ERROR: `3n`
  };

  const e3 = match (x) {
    3n => 0,
    const test => test as -3n, // OK: only `-3n` remains after removing `3n`
  };
}

// Identifier patterns
{
  declare const x: 1 | 2;

  declare const one: 1;
  declare const two: 2;

  const e = match (x) {
    one => 0,
    const test => test as empty, // ERROR: `2`
  };
}

// `undefined`
{
  declare const x: 1 | void;

  const e = match (x) {
    1 => 0,
    const test => test as empty, // ERROR: void
  };
}

// Maybe types
{
  declare const x: ?1;

  const e = match (x) {
    1 => 0,
    const test => test as empty, // `null | undefined`
  };
}

// Member patterns
{
  declare const x: 1 | 2;

  declare const o: {
    one: 1,
    two: 2,
  };

  const e = match (x) {
    o.one => 0,
    const test => test as empty, // ERROR: `2`
  };
}

// Or pattern
{
  declare const x: 1 | 2 | 3;

  const e = match (x) {
    1 | 2 => true,
    const test => test as empty, // ERROR `3`
  };
}

// Patterns with guard could match or not match
{
  declare const x: 1 | 2;

  declare function f(): boolean;

  const e = match (x) {
    1 => 0,
    2 if (f()) => 0,
    const test => test as empty, // ERROR: `2`
  };
}

// Property exists
{
  declare const x: {foo: void, a: 0} | {bar: void, a: 1};

  const e = match (x) {
    {foo: _, const a} => a as 0,
    const test => test as empty, // ERROR: `{bar: void, a: 1}`
  };
}

// Disjoint object union
{
  declare const x: {type: 'foo', val: number}
                 | {type: 'bar', val: string}
                 | {type: 'baz', val: boolean};

  const e1 = match (x) {
    {type: 'foo', val: const a} => a as number, // OK
    {type: 'bar', val: const a} => a as string, // OK
    const test => test as empty, // ERROR: `{type: 'baz', val: boolean}`
  };

  // Using idents as pattern
  declare const foo: 'foo';
  declare const bar: 'bar';
  declare const baz: 'baz';
  const e2 = match (x) {
    {type: foo, val: const a} => a as number, // OK
    {type: bar, val: const a} => a as string, // OK
    const test => test as empty, // ERROR: `{type: 'baz', val: boolean}`
  };

  // Using members as pattern
  declare const o: {
    foo: 'foo',
    bar: 'bar',
    baz: 'baz',
  };
  const e3 = match (x) {
    {type: o.foo, val: const a} => a as number, // OK
    {type: o.bar, val: const a} => a as string, // OK
    const test => test as empty, // ERROR: `{type: 'baz', val: boolean}`
  };
}

// Combo union of object with sentinel property and primitive value
{
  declare const x: null | {type: 'bar', val: number};

  const e = match (x) {
    {type: 'bar', val: const a} => a as number, // OK
    const test => test as empty, // ERROR: `null`
  };
}

// Or pattern: objects
{
  declare const x: {type: 'foo', val: number}
                 | {type: 'bar', val: string}
                 | {type: 'baz', val: boolean};

  const e = match (x) {
    {type: 'foo', ...} | {type: 'baz', ...} => 0,
    const test => test as empty, // ERROR: `{type: 'bar', val: string}`
  };
}

// Disjoint tuple union
{
  declare const x: ['foo', number]
                 | ['bar', string]
                 | ['baz', boolean];

  const e = match (x) {
    ['foo', const a] => a as number, // OK
    ['bar', const a] => a as string, // OK
    const test => test as empty, // ERROR: `['baz', boolean]`
  };
}

// Combo union of tuples with sentinel property and primitive value
{
  declare const x: null | ['bar', number] | ['foo', string];

  const e = match (x) {
    ['bar', const a] => a as number, // OK
    null => 0,
    const test => test as empty, // ERROR: `['foo', string]`
  };
}

// Tuple length refinements
{
  declare const x: [number]
                 | [string, string]
                 | [boolean, boolean, boolean];

  const e = match (x) {
    [const a] => a as number, // OK
    [const a, _] => a as string, // OK
    const test => test as empty, // ERROR: [boolean, boolean, boolean]
  };
}
{
  declare const x: [number] | Array<string>;

  const e = match (x) {
    [_] => 0,
    const d => d as empty, // ERROR: `Array<string>`
  };
}

// Type parameters keep their identity
{
  function f<T extends {readonly a: 1} | {readonly b: 2}>(x: T): T {
    return match (x) {
      const y => y, // OK
    };
  }

  function g<T extends 'a' | 'b'>(x: T): T {
    match (x) {
      'a' => {
        return x;
      }
      const y => {
        y as 'b'; // OK
        return y; // OK
      }
    }
  }
}

// Opaque types keep their identity
{
  declare opaque type URI: Readonly<{}> | Readonly<{uri: string}>;
  declare function byURI(uri: URI): void;

  declare const u: URI;
  match (u) {
    const x => {
      byURI(x); // OK
    }
  }

  declare const s: {readonly e: URI} | {readonly b: null};
  match (s) {
    {e: const e} => {
      byURI(e); // OK
    }
    _ => {}
  }
}

// A value flows into an opaque type narrowed by patterns through its lower bound only if it is in
// the values left
{
  declare opaque type V super 'a' | 1 extends 'a' | 'b' | 1;
  declare const v: V;
  match (v) {
    'a' => {}
    const w => {
      let x = w;
      x = 1; // OK
      x = 'a'; // ERROR
    }
  }
}

// An opaque type with an intersection upper bound preserves all members of its bound
{
  declare class Base {
    toString(): string;
  }
  declare opaque type Elem: {...};
  declare opaque type O: Base & Elem;
  declare opaque type SubO: O;

  declare const x: 'a' | O;
  match (x) {
    'a' => {}
    const o => {
      o as O; // OK
      o as Base; // OK
      o as Elem; // OK
      o as string; // ERROR
    }
  }

  declare const y: SubO | null;
  match (y) {
    null => {}
    const o => {
      o as SubO; // OK
      o as O; // OK
      o as Elem; // OK
      o as number; // ERROR
    }
  }

  declare const z: {kind: 'a', v: SubO} | {kind: 'b', v: number};
  match (z) {
    {kind: 'a', const v} => {
      v as SubO; // OK
      v as Elem; // OK
    }
    {kind: 'b', const v} => {
      v as number; // OK
    }
  }
}

// Direct intersections preserve all members in bindings and stay exhaustive across unions, tuples,
// primitives, brands, and interfaces
{
  declare const obj: {foo: 0, ...} & {bar: 1, ...};
  match (obj) {
    const y => {
      y as {foo: 0, ...}; // OK
      y as {bar: 1, ...}; // OK
      y as {foo: 0, ...} & {bar: 1, ...}; // OK
    }
  }

  type Common = {id: string, ...};
  type Action = ({type: 'a', x: number, ...} | {type: 'b', y: string, ...}) & Common;
  declare const action: Action;
  match (action) {
    {type: 'a', ...} => {}
    {type: 'b', ...} => {}
  }
  match (action) {
    {type: 'a', ...} => {}
    const rest => {
      rest as {type: 'b', y: string, ...}; // OK
      rest as Common; // OK
      rest as {type: 'a', x: number, ...}; // ERROR
    }
  }

  declare opaque type Brand;
  declare const brandedObj: {a: 1, ...} & Brand;
  match (brandedObj) {
    {a: 1, ...} => {}
  }
  match (brandedObj) {
    const y => {
      y as {a: 1, ...}; // OK
      y as Brand; // OK
    }
  }

  declare const brandedLit: ('a' | 'b') & Brand;
  match (brandedLit) {
    'a' => {}
    const y => {
      y as 'b'; // OK
      y as Brand; // OK
      y as 'a'; // ERROR
    }
  }

  interface I1 {
    name: string;
  }
  interface I2 {
    age: number;
  }
  declare const maybeI: ?(I1 & I2);
  const name = match ([maybeI]) {
    [{const name, ...}] => name as string, // OK
    _ => '',
  };

  // Recursive intersection aliases terminate cleanly
  type Growing<X> = Growing<Array<X>> & {b: 1};
  declare const g: Growing<number>;
  match (g) { _ => {} }
  type GrowingUnion<X> = (GrowingUnion<Array<X>> & {b: 1}) | null;
  declare const gu: GrowingUnion<number>;
  match (gu) {
    null => {}, _ => {}
  }
  declare opaque type RecO<X>: RecO<Array<X>> & {b: 1};
  declare const ro: RecO<number>;
  match (ro) {
    _ => {}
  }

  // Narrowing an intersection replaces only the narrowed member, never resurrecting
  // eliminated union branches
  type A = {kind: 'a', onlyOnA: number};
  type B = {kind: 'b', onlyOnB: string};
  type Extra = {id: string};
  declare const unionInter: (A | B) & Extra;
  match (unionInter) {
    {kind: 'a', ...} => {}
    const rest => {
      if (rest.kind === 'a') { // ERROR: invalid-compare ("b" vs "a")
        rest as empty; // OK
      }
      const copy = {...rest};
      copy as {kind: 'b', onlyOnB: string, id: string}; // OK
      declare const v: Values<typeof rest>;
      v as string; // OK
    }
  }

  type NestedAB = (A | B) & Extra;
  declare const nestedInter: NestedAB & {tag: string};
  match (nestedInter) {
    {kind: 'a', ...} => {}
    const rest => {
      rest as B; // OK
      rest as Extra; // OK
      rest as {tag: string}; // OK
      const copy = {...rest};
      copy as {kind: 'b', onlyOnB: string, id: string, tag: string}; // OK
    }
  }
}

function positiveLiteral<T extends string>(x: 'b' & T): 'a' {
  return match (x) {
    'b' as const y => y, // ERROR: y is 'b' & T, not empty
  };
}

function positiveUnion<T extends string>(x: ('a' | 'b') & T): T {
  const b: 'b' = 'b';
  match (x) {
    'a' as const y => {
      y as 'a';
      y as 'b'; // ERROR
      return y;
    }
    b as const y => {
      y as 'b';
      y as 'a'; // ERROR
      return y;
    }
  }
}

function positiveMember<T extends string, U extends string>(x: ('a' & T) | ('b' & U)): T | null {
  return match (x) {
    'a' as const y => y,
    'b' => null,
  };
}

function literalIntersection<T extends string>(x: T & 'a', y: 'a' & T, z: T & ('a' | 'b')) {
  match (x) { 'a' => {} }
  match (y) { 'a' => {} }
  match (z) { x => {}, 'b' => {} }
  match (z) { y => {}, 'b' => {} }
  match (z) {
    'a' => {}
    const rest => {
      rest as T;
      rest as 'b';
    }
  }
}

function overlappingBounds<T extends 'a' | 'b'>(x: T & ('b' | 'c')) {
  match (x) { 'b' => {} }
}

function bottom(x: (empty & 'a') | 'b', y: (('a' & 'b') & string) | 'c') {
  match (x) { 'b' => {} }
  match (y) { 'c' => {} }
}

// A recursive edge cut off in a union doesn't prove that only 'a' is possible.
type Recursive<T> = T extends [[[[number]]]] ? 'b' : ('a' | 'b') & ('a' | Recursive<[T]>);
function recursiveIntersection(x: Recursive<number>) {
  match (x) { 'a' => {}, 'b' => {} }
}

function residual(x: (('a' | 'b') & ('b' | 'c')) | 'a'): 'b' {
  return match (x) {
    'a' => 'b',
    const rest => rest,
  };
}

declare opaque type OnlyA: 'a';
type Limited = (OnlyA | 'b') & ('a' | 'c');
function nestedResidual<T extends Limited>(x: (T & string) | 'b') {
  match (x) {
    'b' => {}
    const rest => {
      rest as T;
      rest as OnlyA;
    }
  }
}

function residualBounds<T extends 'b', U extends 'b'>(
  x: (('a' | T | 'c') & ('a' | U | 'd')) | 'c',
) {
  match (x) {
    'a' | 'c' => {}
    const rest => {
      rest as T;
      rest as U;
    }
  }
}

enum Choice { A, B, C }
function enumResidual<T extends Choice>(x: T & Choice): string {
  return match (x) {
    Choice.A => '',
    const rest => rest, // ERROR: one Choice value type, not one error per member
  };
}
function rawEnumResidual(x: (Choice | 0) & (Choice | 1)): string {
  return match (x) {
    Choice.A => '',
    const rest => rest, // ERROR: the same applies without a generic bound
  };
}
