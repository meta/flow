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
type S = {a: 1} | {b: 2} | {c: 3} | {d: 4} | {e: 5} | {f: 6} | {g: 7} | {h: 8} | {i: 9} | {j: 10};
declare const s: S;
const spreadErr = {...s, ...s, ...s};

// 6. Type destructor evaluation without use_op (type-level object spread)
type TypeSpreadErr = {...S, ...S, ...S};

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
  & (<T>(x: T, y: Readonly<{...T, ...T, ...T}>) => string)
  & (<T>(x: T) => number);
const recoveredDestructor: number = overloadedDestructorRecover(s);

// 9. Cross-file EvalT destructor drops use_op: stays in this file rather than misplacing to types.js
type CrossFileEvalErr = CrossFileMapped<{...S, ...S, ...S}>;
declare const crossFileVal: CrossFileEvalErr;
crossFileVal;
