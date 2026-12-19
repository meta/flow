/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare interface MyWindow {
  title: string;
  selfRef: MyWindow;
}
declare var myWindow: MyWindow;
declare interface MyBox<T> {
  value: T;
  clone(): this;
}
declare function overloaded(x: number): string;
declare namespace GlobalNs {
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
declare class LibGlobalClass {
  x: number;
}
declare interface LibGlobalIface {
  base: boolean;
}
declare function globalFnWithNs(): void;
declare namespace globalFnWithNs {
  export type Old = string;
}
declare function globalFnWithIface(): void;
declare interface LibAbstractIface {
  a: number;
}
declare namespace GlobalNs {
  export interface NestedBar {
    base: number;
  }
}

declare interface Console {
  domLog(): number;
}
declare var console: Console;

declare module 'node:console' {
  namespace console {
    interface Console {
      readonly Console: {
        prototype: Console;
        new (): Console;
      };
      customLog(msg: string): boolean;
    }
  }
  var console: console.Console;
  export = console;
}
