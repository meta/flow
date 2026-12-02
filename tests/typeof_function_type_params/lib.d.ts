/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// tsc --strict accepts this file and gives `typeof x` the type of the parameter `x`.

export declare class TextNodeLike {
  text: string;
}

// Lexical's `$patchStyle`.
export declare function patchStyle(
  target: TextNodeLike,
  patch: Record<string, string | null | ((current: string | null, _target: typeof target) => string)>,
): void;

export type Handler<T> = (value: T, prev: typeof value) => void;

export interface Box<T> {
  v: T;
}
export declare function prop<T>(x: {v: T}, y: typeof x.v): typeof x.v;
export declare function unbox<T>(b: Box<T>, y: typeof b.v): typeof b.v;

// The inner `x` shadows the outer one in the inner function type only.
export declare function shadow(
  x: number,
  cb: (x: string, y: typeof x) => void,
): typeof x;

export declare function optional(x?: number, y?: typeof x): void;

export declare class Builder {
  set(x: this, cb: (b: typeof x) => void): typeof x;
}

export class Bodyless {
  m(x: number): typeof x;
}

// A parameter is not a type: the return type is the global `Error`.
export declare function err(Error: string): Error;

// `x` is a `number`, so the inner `T` captures nothing.
export declare function noCapture<T>(x: number, f: <T>(y: T, z: typeof x) => T): void;

// The type of `x` is the outer type parameter, which an inner binder shadows. Flow
// substitutes type parameters by name, so these are unsupported.
export declare function capture1<T>(x: T, f: <T>(y: T, z: typeof x) => void): void;
export declare function capture2<K>(x: K, o: {[K in 'a' | 'b']: typeof x}): void;
export declare function capture3<U>(
  x: U,
  c: U extends [infer U] ? typeof x : never,
): void;
