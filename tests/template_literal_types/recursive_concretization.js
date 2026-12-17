// Recursive conditional alias: must terminate without stack overflow or exponential re-expansion.
type C<X> = X extends 0 ? '0' : `${C<X>}${C<X>}`;
declare const c: C<1>;
c as string; // OK
c as '0'; // ERROR

// Direct self-referential template literal.
type T = `${T}${T}`;
declare const t: T;
t as string; // OK

// Self-referential template literal through an identity alias must stay string-general, not collapse.
type Id<X> = X;
type Loop2 = `${Id<Loop2>}${Id<Loop2>}`;
declare const loop2: Loop2;
loop2 as string; // OK
loop2 as ''; // ERROR

// Infinite union inside a template placeholder must not falsely collapse to finite strings.
type T3 = `a${'x' | Id<T3>}`;
declare const t3: T3;
t3 as 'ax'; // ERROR

// Finite nested generic template literal still resolves to exact string literals.
type Wrap<X> = `[${X}]`;
declare const w: Wrap<Wrap<'a'>>;
w as '[[a]]'; // OK
