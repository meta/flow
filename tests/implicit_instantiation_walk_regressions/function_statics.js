// Function statics (including TS function+namespace merges) against object and interface types.
import {
  promisify,
  runPromisified,
  extractBoth,
  takeObj,
  takeIndexed,
  exists,
  exec,
  readFile,
  setImmediate,
  withType,
  fnWithTag,
  takeCallableObj,
  takeCallableI,
  takeUnionObj,
  getFnName,
  getFnNameI,
  takeOptProp,
  takeOptCond,
  plain,
  Holder,
} from 'ts_promisify';

const pExists = promisify(exists);
pExists('a') as Promise<boolean>; // ok
pExists('a') as Promise<string>; // error

const pExec = promisify(exec);
pExec('ls') as Promise<{stdout: string}>; // ok
pExec('ls', {encoding: 'buffer'}) as Promise<{stdout: Uint8Array}>; // ok
pExec('ls') as Promise<{stdout: number}>; // error

const pReadFile = promisify(readFile);
pReadFile('a') as Promise<Uint8Array>; // ok
pReadFile('a', 'utf8') as Promise<string>; // ok
pReadFile('a', 'utf8') as Promise<number>; // error

const pSetImmediate = promisify(setImmediate);
pSetImmediate() as Promise<void>; // ok
pSetImmediate(42) as Promise<number>; // ok
pSetImmediate(42) as Promise<string>; // error

const pWithType = promisify(withType);
pWithType('a') as Promise<string>; // ok
pWithType('a') as Promise<number>; // error

// Plain function without __promisify__ falls through to the callback overload.
const pPlain = promisify(plain);
pPlain('a') as Promise<number>; // ok
pPlain('a') as Promise<string>; // error

// Dependent callback argument uses TCustom inferred from generic/overloaded fn+ns statics.
const r1 = runPromisified(readFile, f => f('a', 'utf8'));
r1 as Promise<string>; // ok
r1 as Promise<number>; // error

const r2 = runPromisified(setImmediate, f => f(42));
r2 as Promise<number>; // ok
r2 as Promise<string>; // error

// Call signature and statics inferred together.
const both = extractBoth(fnWithTag);
both as [number, string]; // ok
both as [string, number]; // error

// TS object type target accepts function statics; indexed object rejects it.
takeObj(fnWithTag) as string; // ok
takeObj(fnWithTag) as number; // error
takeIndexed(fnWithTag); // error

// Plain function and method (dummy_static) must not satisfy required static properties.
takeObj(plain); // error
declare const holder: Holder;
takeObj(holder.method); // error

// Flow function with statics against Flow inexact object, interface, and exact object.
function flowFn(x: number): void {}
flowFn.tag = 'hello';
declare function flowTakeInexact<T>(x: {tag: T, ...}): T;
declare function flowTakeExact<T>(x: {tag: T}): T;
declare function flowTakeInterface<T>(x: interface {tag: T}): T;
flowTakeInexact(flowFn) as string; // ok
flowTakeInexact(flowFn) as number; // error
flowTakeInterface(flowFn) as string; // ok
flowTakeInterface(flowFn) as number; // error
flowTakeExact(flowFn); // error: exact Flow object rejects function

// Non-ambient Flow function with generic static property against union target.
function flowFnGen() {}
flowFnGen.__promisify__ = function <T>(x: T): Promise<T> {
  return Promise.resolve(x);
};
const pFlowGen = promisify(flowFnGen);
pFlowGen(42) as Promise<number>; // ok
pFlowGen(42) as Promise<string>; // error

// Plain Flow function without statics must error.
function plainFlowFn() {}
flowTakeInexact(plainFlowFn); // error
flowTakeInterface(plainFlowFn); // error

// Genuinely underconstrained type parameter against optional static prop must still error
// (including on a method whose statics are dummy_static `any`).
declare function flowTakeOpt<T>(x: {tag?: T, ...}): T;
flowTakeOpt(plainFlowFn); // error: underconstrained
flowTakeOpt(holder.method); // error: underconstrained

// Callable object/interface with unreached call-signature param must stay unreached in TS mode.
takeCallableObj(() => {}) as unknown; // ok
takeCallableI(() => {}) as unknown; // ok

// Union of object types skips non-fitting branch for a function with statics.
takeUnionObj(fnWithTag) as number; // ok
takeUnionObj(fnWithTag) as string; // error

// Function.prototype properties resolve through FunProtoT on both objects and interfaces.
getFnName(fnWithTag) as string; // ok
getFnName(fnWithTag) as number; // error
getFnNameI(fnWithTag) as string; // ok
getFnNameI(fnWithTag) as number; // error

// TS optional static prop accounts consistently on functions and methods (dummy_static).
takeOptProp(fnWithTag) as unknown; // ok
takeOptProp(holder.method) as unknown; // ok

// Optional bare-marker property with generic value resolves before deferred conditionals.
takeOptCond({a: <U>(x: U): U => x}, 'ok'); // ok


