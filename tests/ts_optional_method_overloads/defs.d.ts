/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export interface Animal {
  name: string;
}
export interface Dog extends Animal {
  bark(): void;
}

export interface OptOver {
  m?(x: string): number;
  m?(x: number): string;
}

export type ObjOpt = {
  m?(x: string): number;
  m?(x: number): string;
};

export type ObjReq = {
  m(x: string): number;
  m(x: number): string;
};

export interface MergedOpt {
  m?(x: string): number;
}
export interface MergedOpt {
  m?(x: number): string;
}

export interface MergedMixed {
  m(x: string): number;
}
export interface MergedMixed {
  m?(x: number): string;
}

export declare class DeclCls {
  m?(x: string): number;
  m?(x: number): string;
  static s?(x: string): number;
  static s?(x: number): string;
}

export declare class DeclClsMerged {
  m?(x: string): number;
}
export interface DeclClsMerged {
  m?(x: number): string;
}

export class AmbientCls {
  m?(x: string): number;
  m?(x: number): string;
  static s?(x: string): number;
  static s?(x: number): string;
}

export declare const sym: unique symbol;
export interface SymIface {
  [sym]?(x: string): number;
  [sym]?(x: number): string;
}
export type SymObj = {
  [sym]?(x: string): number;
  [sym]?(x: number): string;
};

export interface BivOpt {
  m?(x: Animal): number;
  m?(x: string): string;
}

export interface ThisOpt {
  tag: string;
  m?(this: ThisOpt, x: string): number;
  m?(this: ThisOpt, x: number): string;
}

export interface ReqOver {
  m(x: string): number;
  m(x: number): string;
}

export interface CrossOptCtor {
  constructor?(): number;
}

export declare class DeclOptCtor {
  constructor?(x: number);
  static constructor?(): number;
}

export const KEY_CTOR = 'constructor' as const;
export declare class BaseCtor {
  constructor(x: string);
}
export declare class SubCompCtor extends BaseCtor {
  [KEY_CTOR](x: number): void;
}
export declare class LitComputedCtor {
  ['constructor']?(x: number): void;
}
export declare class BothCtors {
  constructor(x: string);
  ['constructor'](x: number): void;
}

export const KEY_M = 'm' as const;
export interface IfaceMixedComputed {
  tag: string;
  m(x: string): number;
  [KEY_M]?(x: number): string;
}

export type CompFirst = {
  [KEY_M]?(x: 'magic'): boolean;
  m?(x: string): number;
};

export type SymObjOrder = {
  [sym]?(x: 'magic'): boolean;
  [sym]?(x: string): number;
};

export type CompFieldSandwich = {
  [KEY_M]?(x: string): number;
  m: boolean;
  [KEY_M]?(x: number): string;
};

export type ObjMixed = {
  m(x: string): number;
  m?(x: number): string;
};
