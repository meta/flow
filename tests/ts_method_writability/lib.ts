/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export interface Animal {
  a: number;
}
export interface Dog extends Animal {
  b: number;
}

export interface I {
  m(x: number): void;
}

export interface IOver {
  m(x: number): number;
  m(x: string): string;
}

export interface IOpt {
  m?(x: number): void;
}

export type ObjMethods = {
  m(x: number): void;
  opt?(x: number): void;
};

export interface IRO {
  readonly m: (x: number) => void;
}

export interface Handler {
  handle(a: Animal): void;
}

export interface PropHandler {
  handle: (a: Animal) => void;
}

export interface Base {
  b(x: number): void;
}

export interface Derived extends Base {
  d(x: string): void;
}

export interface Merged {
  m(x: number): number;
}
export interface Merged {
  m(x: string): string;
}

export declare const sym: unique symbol;
export interface ISym {
  [sym](x: number): void;
}

export interface IThis {
  m(this: IThis, x: number): void;
}

export declare class DeclClass {
  m(x: number): void;
  static sm(x: number): void;
  readonly rp: (x: number) => void;
}

export class TsClass {
  m(x: number): void {}
  static sm(x: number): void {}
  #pm(x: number): void {}
  testPrivate(): void {
    this.#pm = (x: number) => {}; // ERROR: private methods are not writable
  }
}

export type MappedI = { [K in keyof I]: I[K] };
export type TsPick<T, K extends keyof T> = { [P in K]: T[P] };
export type CustomRO<T> = { readonly [K in keyof T]: T[K] };
export type Mutable<T> = { -readonly [K in keyof T]: T[K] };
export type MappedHandler = { [K in keyof Handler]: Handler[K] };

export const objLit = { m(x: number): void {} };
export const objLitConst = { m(x: number): void {} } as const;
export const objLitFrozen = Object.freeze({ x: 1, m(x: number): void {} });
export const handlerLit = { handle(a: Animal): void {} };
export type TsOther = { x: number };
