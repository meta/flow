type C<T> = T extends {c: number, ...} ? 1 : 0;

// The whole intersection is checked against the extends type, whichever member has `c`.
const a1: C<{a: string, ...} & {c: number, ...}> = 1; // ok
const a2: C<{a: string, ...} & {c: number, ...}> = 0; // error
const a3: C<{c: number, ...} & {a: string, ...}> = 1; // ok
const a4: C<{c: number, ...} & {a: string, ...}> = 0; // error

// Neither member has `c`.
const b1: C<{a: string, ...} & {b: string, ...}> = 0; // ok
const b2: C<{a: string, ...} & {b: string, ...}> = 1; // error

// A check type that is generic in an alias.
type E<T> = C<T & {c: number}>;
const e1: E<{a: string}> = 1; // ok
const e2: E<{a: string}> = 0; // error

// A check type that is generic in a function.
function f<T>(x: C<{a: string} & T>, y: C<T & {c: number}>) {
  const x1: 0 | 1 = x; // ok
  const x2: 1 = x; // error
  const y1: 1 = y; // ok
  const y2: 0 = y; // error
}

function g<T extends {c: number}>(x: C<{a: string} & T>) {
  const x1: 1 = x; // ok
  const x2: 0 = x; // error
}

// In the true branch of a conditional type kept abstract, the intersection satisfies the extends
// type.
type GetC<T> = T extends {readonly c: unknown, ...} ? T['c'] : 'none';
function h<T>(x: GetC<T & {a: string}>) {
  if (x) {} // ok
}

// Polymorphic members, such as overloads, are checked monomorphized, as a polymorphic value is.
type RT<T> = T extends (...args: ReadonlyArray<empty>) => infer R ? R : 'none';
declare function ov<T extends string>(x: T): T;
declare function ov<T extends string>(x: T, y: number): T;
const r1: RT<typeof ov> = 'a'; // ok
const r2: RT<typeof ov> = 1; // error
