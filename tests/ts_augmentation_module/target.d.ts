/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {Size} from './tdep';

export interface Widget {
  name: string;
  size: Size;
  selfRef: Widget;
}
export declare const widget: Widget;
export interface Box<T> {
  value: T;
  clone(): this;
}
export declare function overloaded(x: number): string;
export declare namespace Ns {
  export interface Existing {
    a: number;
  }
  export const baseVal: number;
  export namespace Inner {
    export interface NestedTarget {
      base: string;
    }
  }
}
export declare class TargetClass {
  x: number;
}
export interface TargetIface {
  base: boolean;
}
export declare function fnWithNs(): void;
export declare namespace fnWithNs {
  export type Old = string;
}
export declare function fnWithIface(): void;
export declare const libNs: typeof LibNs;
export interface AbstractIface {
  a: number;
}
export declare namespace Ns {
  export interface NestedBar {
    base: number;
  }
}
export interface TargetTypeOnly {
  fromTarget: number;
}
export declare const targetValOnly: number;
