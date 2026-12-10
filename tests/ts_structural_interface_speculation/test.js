const interfaceMissing: RequiredInterface = resolvedLower; // ERROR: one error for the resolved structural interface mismatch
const interfaceIncompatible: RequiredInterface = incompatibleLower; // ERROR: one error for the first resolved property incompatibility
const interfaceCompatible: RequiredInterface = compatibleLower; // OK

// Optional-property soundness in both orders
class EmptyClass {}
interface FlowWithOptional {
  a?: number;
  b: string;
}
declare const badOptionalIntersection: {a: string, b: string} & EmptyClass;
const _badOpt: FlowWithOptional = badOptionalIntersection; // ERROR
declare const badOptionalReversed: EmptyClass & {a: string, b: string};
const _badOptRev: FlowWithOptional = badOptionalReversed; // ERROR

// Generic interface satisfied by split intersection
interface GenericBox<T> {
  a: T;
  b: string;
}
function testGenericInterface<X>(x: ({a: number, ...} & {b: string, ...}) & X): GenericBox<number> {
  return x; // OK
}

// Primitives must still be rejected in Flow mode even when intersected
interface HasToString {
  toString(): string;
}
function testPrimIntersection<T extends number>(x: T & number): HasToString {
  return x; // ERROR
}

// Indexed interface soundness
interface FlowHasDict {
  a: number;
  [k: string]: number;
}
function testDictIntersection<T>(x: ({a: number, ...} & {b: boolean, ...}) & T): FlowHasDict {
  return x; // ERROR
}
function testUnindexedInexactDict<T>(
  x: ({a: number, ...} & {b: number, ...}) & T,
): FlowHasDict {
  return x; // ERROR - unindexed inexact object may have non-number props
}

interface NumIndexed {
  a: number;
  b: number;
  [k: number]: number;
}
function testNumIndexedKeyMismatch<T>(
  x: ({a: number, foo: string, ...} & {b: number, ...}) & T,
): NumIndexed {
  return x; // ERROR
}

// Generic interface nominal type_args must still be enforced when a branch matches by class_id
interface Phantom<T> {
  a: number;
}
declare const phantomInter: Phantom<string> & {extra: boolean};
const _badPhantom: Phantom<number> = phantomInter; // ERROR

// Shared property intersection (narrowing optional/union/nested-object props across members)
interface RequiredPair {
  a: number;
  b: string;
}
function testNarrowingRequiredProp<T>(
  x: ({a?: number, b: string, ...} & {a: number, ...}) & T,
): RequiredPair {
  return x; // OK
}
function testNarrowingUnionProp<T>(
  x: ({a: number | string, b: string, ...} & {a: number, ...}) & T,
): RequiredPair {
  return x; // OK
}
interface NestedTarget {
  nested: {x: number, y: string, ...};
}
function testMergedNestedProp<T>(
  x: ({nested: {x: number, ...}, ...} & {nested: {y: string, ...}, ...}) & T,
): NestedTarget {
  return x; // OK
}

// Opaque types with object upper bounds
opaque type OpA: {a: number, ...} = {a: number, ...};
opaque type OpB: {b: string, ...} = {b: string, ...};
function testOpaqueIntersection<T>(x: (OpA & OpB) & T): RequiredPair {
  return x; // OK
}

// Flow-mode interface extending class
class FlowBase {
  base: number = 0;
}
interface FlowBaseWithExtra extends FlowBase {
  extra: string;
}
function testFlowExtendsClass<T>(x: {base: number, extra: string} & T): FlowBaseWithExtra {
  return x; // OK
}

// Implicit instantiation across split intersection members (including optional props and Required<...>)
interface RuleDef<L, R> {
  create(ctx: L): void;
  readonly meta?: R;
}
declare function defineRule<L, R>(r: RuleDef<L, R>): [L, R];
function testOptionalWalk<T>(
  rule: ({create(ctx: number): void, ...} & {meta: string, ...}) & T,
): [number, string] {
  return defineRule(rule); // OK
}
declare function takeInterface<T, U>(x: interface {a: T, b: U}): [T, U];
function testWalkInterfaceIntersection<X>(v: {a: number} & {b: string} & X): [number, string] {
  return takeInterface(v); // OK
}
function testWalkRequiredMember<X>(
  v: ({a: number, ...} & Required<{b?: string, ...}>) & X,
): [number, string] {
  return takeInterface(v); // OK
}

// Callable interface with `extends` (`IntersectionT(Base, FunProtoT)`)
function testCallableWithBase<T>(x: {(): void, a: number} & T): CallableWithBase {
  return x; // OK
}
function testSplitCallableWithBase<T>(x: ({(): void} & {a: number}) & T): CallableWithBase {
  return x; // OK
}

// Optional interface property with generic intersection
function testOptionalValid<T extends {req2: boolean, opt?: {a: number}}>(
  x: {req1: string} & T,
): WithOptional {
  return x; // OK
}
function testOptionalInvalid<T extends {req2: boolean, opt: string}>(
  x: {req1: string} & T,
): WithOptional {
  return x; // ERROR
}

// TS interface extending a class checks class members structurally and skips overridden members
function testInterfaceOverClass<T>(
  x: {base: number, keep: boolean, extra: string} & T,
): InterfaceOverClass {
  return x; // OK
}
function testSplitInterfaceOverClass<T>(
  x: ({base: number, ...} & {keep: boolean, ...} & {extra: string, ...}) & T,
): InterfaceOverClass {
  return x; // OK
}

// Disjoint primitives reduce to `empty` before TS primitive promotion
function testDisjointPrimitives<T extends string>(x: T & number): TsEmptyTarget {
  return x; // OK
}
function testDisjointSingletons<T extends 1>(x: T & 2): TsEmptyTarget {
  return x; // OK
}

// Abstract constructor intersected with props must stay abstract
declare const abstractCtor: typeof TsAbstractBase & {tag: number};
const _badAbstract: TsConcreteCtor = abstractCtor; // ERROR

// Class implementing generic interface must still enforce type_args via `implements`
declare class ImplPhantom implements Phantom<string> {
  a: number;
}
declare const implPhantomInter: ImplPhantom & {extra: boolean};
const _badImplPhantom: Phantom<number> = implPhantomInter; // ERROR

// Flow `EClassToObject` must not be bypassed for interface intersections
interface FlowExtra {
  b: string;
}
declare const ifaceInter: GenericBox<number> & FlowExtra;
const _badClassToObj: {a: number, ...} = ifaceInter; // ERROR

// Mixed Flow + TS intersection must not weaken Flow exactness or invariance
declare const mixedExact: {a: number, extra: string, ...} & TsTag<string>;
const _badMixedExact: {a: number} = mixedExact; // ERROR
declare const mixedMut: {a: 1, ...} & TsTag<string>;
const _badMixedMut: {a: number, ...} = mixedMut; // ERROR

// Distinct instantiations of generic interface with empty `own_props` must not collide
declare const wrappedInter: TsWrapper<{a: number, ...}> & TsWrapper<{b: string, ...}>;
const _wrappedOk: {value: {a: number, b: string, ...}, ...} = wrappedInter; // OK

// Overload-order preservation in implicit instantiation when a single branch succeeds
interface CallC1 {
  (x: number): string;
}
interface CallC2 {
  (x: number): number;
  tag: number;
}
interface CallTarget<T> {
  (x: number): T;
  tag: number;
}
declare function inferCall<T>(x: CallTarget<T>): T;
declare const callInter: CallC1 & CallC2;
const _callRes: number = inferCall(callInter); // OK

// Open TS object intersected with Flow function must not become Flow-exact
declare const tsObjWithFlowFn: TsOpenObj & (() => void);
const _badTsFlowExact: {a: number, (): void} = tsObjWithFlowFn; // ERROR

// Generic class statics preserved across intersection
declare const genClassInter: typeof TsGenStatic & {extra: string};
const _genClassStatics: {create: number, extra: string, ...} = genClassInter; // OK
