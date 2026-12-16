/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export {};

// The blocks below see this, not the builtin `Partial`.
type Partial<T> = {wrapped: T};
type Shadowed = Partial<number>;

declare module './target' {
  interface BrandNew {
    second: string;
  }

  interface MutualB {
    a: MutualA;
    bVal: boolean;
    shadowed: Shadowed;
  }

  interface NewClass {
    b: string;
  }

  function multiFn(x: string): string;

  namespace newFnWithTypeNs {
    type Res = string;
  }
}

declare module './barrel' {
  interface Widget {
    viaBarrel: number;
    barrelParent?: Widget;
    barrelHelper?: Ns.Existing;
  }

  namespace Ns {
    const viaBarrelNs: number;
  }
}

declare module './reexport_alias' {
  interface AliasedWidget {
    viaAlias: boolean;
    aliasSelf?: AliasedWidget;
  }

  interface PlainAlias {
    viaPlainAlias: string;
  }
}
