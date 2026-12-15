/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {DepPayload, ExtraConfig} from './dep';

type LocalAlias = DepPayload;
const localToken: 'tok' = 'tok';

// Inside the block, `Widget` resolves to the merged `Widget` of './target'.
type Widget = number;

declare module './target' {
  type WidgetAlias = Widget;

  interface Widget {
    payload: DepPayload;
    config: ExtraConfig;
    alias: LocalAlias;
    token: typeof localToken;
    selfWidget: Widget;
    selfViaAlias: WidgetAlias;
    // A target export the augmenting file doesn't import.
    existing: Ns.Existing;
  }

  interface Box<T> {
    unwrap(): T;
    tag: string;
    chain(): this;
  }

  function overloaded(x: string): boolean;

  namespace Ns {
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

  const PAYLOAD: DepPayload;

  interface BrandNew {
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

  interface TargetClass {
    y: string;
  }

  namespace TargetIface {
    export const tag: string;
  }

  class NewClass {
    a: number;
  }

  function multiFn(x: number): number;

  interface Widget {
    inlineDep: import('./dep').DepPayload;
  }

  namespace fnWithNs {
    export type New = number;
  }

  interface fnWithIface {
    x: number;
  }

  abstract class AbstractIface {
    b: string;
  }

  function newFnWithTypeNs(): void;
}

// A second block for the same module in the same file.
declare module './target' {
  interface Widget {
    secondBlock: boolean;
  }
}

export type {LocalAlias, Widget};
