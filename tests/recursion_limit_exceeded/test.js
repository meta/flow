import type {CrossFileMapped, DeepA, DeepB} from './types';
import {
  deepA,
  deepArrA,
  deepUnionA,
  overloadedDeepB,
  takeDeepB,
} from './types';

// 1. AssignVar use_op (cross-file types, error lands on assignment, not types.js)
const assignErr: DeepB = deepA;

// Recursion limit errors remain unsuppressable even with a use_op
// $FlowFixMe[incompatible-type]
const assignUnsuppressable: DeepB = deepA;

// Casting via `as any as TargetType` bypasses the check cleanly
const assignCastWorkaround: DeepB = deepA as any as DeepB;

// 2. FunCall use_op
takeDeepB(deepA);

// 3. Cast use_op (cross-file target type)
deepA as DeepB;

// 4. Unification with use_op
const unifyErr: Array<DeepB> = deepArrA;

// 5. Object spread use_op
type S =
  | {a: 1} | {b: 2} | {c: 3} | {d: 4} | {e: 5}
  | {f: 6} | {g: 7} | {h: 8} | {i: 9} | {j: 10}
  | {k: 11} | {l: 12} | {m: 13} | {n: 14} | {o: 15}
  | {p: 16} | {q: 17} | {r: 18} | {s: 19} | {t: 20}
  | {u: 21} | {v: 22} | {w: 23} | {x: 24} | {y: 25};
type O = {a: number};
declare const o: O;
declare const s: S;
const spreadErr = {...s};

// 6. Type destructor evaluation without use_op (type-level object spread)
type TypeSpreadErr = {...S, ...O};

// Sibling spreads do not accumulate depth linearly across operands
const wideValueSpread = {
  ...o, ...o, ...o, ...o, ...o, ...o, ...o, ...o, ...o, ...o,
  ...o, ...o, ...o, ...o, ...o, ...o, ...o, ...o, ...o, ...o,
  ...o, ...o, ...o, ...o, ...o, ...o,
};
wideValueSpread.a as number; // ok
type WideTypeSpread = {
  ...O, ...O, ...O, ...O, ...O, ...O, ...O, ...O, ...O, ...O,
  ...O, ...O, ...O, ...O, ...O, ...O, ...O, ...O, ...O, ...O,
  ...O, ...O, ...O, ...O, ...O, ...O,
};
declare const wideTypeSpread: WideTypeSpread;
wideTypeSpread.a as number; // ok

// 7. Union resolution / flow
const unionErr: DeepB | {readonly b: number} = deepUnionA;

// 8. Overloaded call (speculation propagates LimitExceeded as RecursionLimitError)
overloadedDeepB(deepA);

// Optional call on overloaded callee (speculation does not panic on LimitExceeded)
overloadedDeepB?.(deepA);

// Optional overloaded call where branch 1 hits LimitExceeded during speculation,
// but branch 2 matches: must recover via branch 2 with 0 errors.
declare const overloadedRecover:
  & ((x: Array<DeepB>) => string)
  & ((x: Array<DeepA>) => number);
const recoveredOpt: ?number = overloadedRecover?.(deepArrA);

// Overloaded call where branch 1 hits LimitExceeded inside a type destructor
// during speculation, but branch 2 matches: must recover with 0 errors.
declare const overloadedDestructorRecover:
  & (<T>(x: T, y: Readonly<{...T, ...O}>) => string)
  & (<T>(x: T) => number);
const recoveredDestructor: number = overloadedDestructorRecover(s);

// 9. Cross-file EvalT destructor drops use_op: stays in this file rather than misplacing to types.js
type CrossFileEvalErr = CrossFileMapped<{...S, ...O}>;
declare const crossFileVal: CrossFileEvalErr;
crossFileVal;

// 10. Keys of a `typeof` cycle
declare var keysCycleA: typeof keysCycleB;
declare var keysCycleB: keyof typeof keysCycleA;
keysCycleB as string;

// 11. Spread in an array literal (the recursion limit does not escape the literal)
type Wrap<T> = T;
type L0 = [number];
type L1 = Wrap<L0>; type L2 = Wrap<L1>; type L3 = Wrap<L2>; type L4 = Wrap<L3>;
type L5 = Wrap<L4>; type L6 = Wrap<L5>; type L7 = Wrap<L6>; type L8 = Wrap<L7>;
type L9 = Wrap<L8>; type L10 = Wrap<L9>; type L11 = Wrap<L10>; type L12 = Wrap<L11>;
type L13 = Wrap<L12>; type L14 = Wrap<L13>; type L15 = Wrap<L14>; type L16 = Wrap<L15>;
type L17 = Wrap<L16>;
declare const deepList: L17;
[...deepList];

// 12. A member of a union that reaches the recursion limit does not stop the other members
type RecCond<T> = T extends 0 ? number : RecCond<T>;
declare const memberLimit: ({a: RecCond<1>} | {a: string})['a'];
memberLimit as boolean; // error: string ~> boolean

// 13. Running out of depth while projecting an intersection doesn't make the wildcard unused.
type M0 = 0 | 1;
type M1 = (M0 & number) | 2;
type M2 = (M1 & number) | 3;
type M3 = (M2 & number) | 4;
type M4 = (M3 & number) | 5;
type M5 = (M4 & number) | 6;
function limitedMatch(x: M5) {
  match (x) { _ => {} }
}

// 14. A recursion limit during an instanceof refinement is a diagnostic, not a crash.
class P {}
function limitedRefinement(x: P | M5) {
  if (x instanceof P) {
    x;
  }
}

// 15. Concretization can't refine just the prefix of a union it managed to visit.
function partialRefinement(x: null | 'shallow' | L17) {
  if (x != null) {
    x as 'shallow' | null;
  }
}

declare const limitedCtor: new () => (P | L17);
function partialConstructor(x: P | [number]) {
  if (x instanceof limitedCtor) {
    x as P; // error: [number] is still possible
  }
}

// A failed predicate is not a counterexample to the assertion.
function limitedAssert(x: null | 'shallow' | L17): asserts x {
  if (!x) throw null;
}

function partialGuard(x: number | [number], guard: (a: unknown) => a is number | L17) {
  if (guard(x)) {
    x as number; // error: [number] is still possible
  }
}

// A failed speculative subtype shortcut doesn't abort a complete refinement.
declare const overloadedGuard:
  & ((x: unknown, tag: 'a') => x is DeepB)
  & ((x: unknown, tag: 'b') => x is DeepA);
function limitedOverload(x: DeepA | number) {
  if (overloadedGuard(x, 'b')) {
    x.a; // ok
  }
}

enum LimitEnum {
  A,
  B,
}

function enumSwitchDefaultLimit(x: LimitEnum | L17): number {
  switch (x) {
    case LimitEnum.A:
      return 1;
    case LimitEnum.B:
      return 2;
    default: // ok: L17 hit recursion limit, so default is not redundant
      return 3;
  }
}

function enumSwitchIncompleteLimit(x: LimitEnum | L17): number { // error: missing return
  switch (x) {
    case LimitEnum.A:
      return 1;
    case LimitEnum.B:
      return 2;
  }
}

function enumSwitchDeepFirstLimit(x: L17 | LimitEnum): number { // error: missing return
  switch (x) {
    case LimitEnum.A:
      return 1;
    case LimitEnum.B:
      return 2;
  }
}

type U0 = unknown;
type U1 = Wrap<U0>;
type U2 = Wrap<U1>;
type U3 = Wrap<U2>;
type U4 = Wrap<U3>;
type U5 = Wrap<U4>;
type U6 = Wrap<U5>;
type U7 = Wrap<U6>;
type U8 = Wrap<U7>;
type InterLimit = LimitEnum & U8;

function enumSwitchInterLimit(x: InterLimit): number { // ok: exhaustive over LimitEnum
  switch (x) {
    case LimitEnum.A:
      return 1;
    case LimitEnum.B:
      return 2;
  }
}
