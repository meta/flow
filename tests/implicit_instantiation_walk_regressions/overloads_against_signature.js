declare function parse(input: string): number;
declare function parse(input: ReadonlyArray<string>): ReadonlyArray<number>;

declare function apply<A, R>(f: (a: A) => R, a: A): R;

// Overloads against one signature: the last overload, as TypeScript infers from it.
const n = apply(parse, ['1']); // ok
n as number; // error
n as ReadonlyArray<number>; // ok

declare function applyToArray<R>(f: (input: ReadonlyArray<string>) => R): R;
applyToArray(parse) as ReadonlyArray<number>; // ok

// In a parameter of a parameter, the overloads are the target: each of them meets the one
// signature of the argument, in either order.
interface Emitter<E> {
  emit(e: E): void;
  emit(): void;
}
interface EmitterEmptyFirst<E> {
  emit(): void;
  emit(e: E): void;
}
interface StrEmitter {
  emit(e: string): void;
}
declare function listen<E>(f: (em: Emitter<E>) => void): E;
declare function listenEmptyFirst<E>(f: (em: EmitterEmptyFirst<E>) => void): E;
listen((em: StrEmitter) => {}) as string; // ok
listen((em: StrEmitter) => {}) as number; // error
listenEmptyFirst((em: StrEmitter) => {}) as string; // ok
listenEmptyFirst((em: StrEmitter) => {}) as number; // error

type InferUnderParam<F> = F extends (f: ((x: infer U) => void) & ((y: number) => void)) => void
  ? U
  : 'no';
'' as InferUnderParam<(f: (x: string) => void) => void>; // ok
1 as InferUnderParam<(f: (x: string) => void) => void>; // error

// Known gap: tsc infers `R = string` from the last overload and reports that `conv` does not fit
// `(x: string) => string`. The walk drops the evidence of a union member that does not fit, so `R`
// is underconstrained.
declare function conv(x: string): number;
declare function conv(x: number): string;
declare function callOrNull<R>(f: ((x: string) => R) | null): R;
callOrNull(conv);

// A generic overload is inferred from as its base signature, with `T` replaced by its bound.
declare function ctor(n: number): Array<void>;
declare function ctor<T>(...items: Array<T>): Array<T>;
declare const fromCtor: ReturnType<typeof ctor>;
fromCtor as Array<unknown>; // ok
fromCtor as Array<number>; // error
// Bounds that name other type parameters are followed to the end.
declare function chain(x: number): number;
declare function chain<A, B extends A, C extends B>(x: C): C;
[1].map(chain) as Array<unknown>; // ok
// A generic argument is still instantiated in the context of the parameter.
declare function identity<T>(x: T): T;
[1, 2].map(identity) as Array<number>; // ok

// tsc infers from the argument to the parameter in a write-only property, and from the hint to
// the return type: a single signature there meets each overload.
declare function viaWriteOnly<E>(o: {writeonly cb: ((e: E) => void) & (() => void)}): E;
declare const writeOnly: {writeonly cb: (e: string) => void};
viaWriteOnly(writeOnly) as string; // ok
declare function mk<T>(): ((x: T) => T) & (() => void);
const fromHint: (x: string) => string = mk(); // ok
