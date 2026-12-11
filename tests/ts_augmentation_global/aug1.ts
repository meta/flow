/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {DepPayload, ExtraConfig} from './dep';

type LocalAlias = DepPayload;
const localToken: 'tok' = 'tok';

// Inside `declare global`, `MyWindow` resolves to the global `MyWindow`.
type MyWindow = number;

declare global {
  type WinAlias = MyWindow;

  interface MyWindow {
    selfRef: MyWindow;
    payload: DepPayload;
    config: ExtraConfig;
    alias: LocalAlias;
    token: typeof localToken;
    selfWin: MyWindow;
    selfViaAlias: WinAlias;
  }

  interface MyBox<U> {
    unwrap(): U;
    tag: string;
    chain(): this;
  }

  function overloaded(x: string): boolean;

  namespace GlobalNs {
    interface Existing {
      b: string;
    }
    interface Added {
      flag: boolean;
    }
    const extraVal: DepPayload;
    namespace Inner {
      interface NestedTarget {
        fromOuter: Existing;
      }
    }
    namespace NestedBar {
      export const tag: string;
    }
  }

  const MY_GLOBAL_PAYLOAD: DepPayload;

  interface BrandNewGlobal {
    first: number;
  }

  interface LinkedNode {
    next: LinkedNode;
    val: number;
  }

  interface MutualA {
    b: MutualB;
    aVal: string;
  }

  interface LibGlobalClass {
    y: string;
  }

  namespace LibGlobalIface {
    export const tag: string;
  }

  class NewGlobalClass {
    a: number;
  }

  function multiGlobalFn(x: number): number;

  interface MyWindow {
    inlineDep: import('./dep').DepPayload;
  }

  namespace globalFnWithNs {
    export type New = number;
  }

  interface globalFnWithIface {
    x: number;
  }

  abstract class LibAbstractIface {
    b: string;
  }

  function newFnWithTypeNs(): void;
}

export type {LocalAlias, MyWindow};
