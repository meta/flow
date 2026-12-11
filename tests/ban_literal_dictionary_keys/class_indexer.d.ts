/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

declare namespace AmbientClasses {
  class BadClass {
    [key: 'a']: number; // error
    static [key: 1 | 2]: string; // error
  }

  class OkClass {
    [key: string]: number; // ok
    static [key: number]: string; // ok
  }

  class MultiClass {
    [key: 'a']: number; // error
    [key: string]: string; // ok
  }

  class SelfKeyofClass {
    k: string;
    [key: keyof this]: number; // error: keyof this is 'k' (must not panic)
  }

  type BadRead = BadClass['a']; // error: prop-missing
  type AssertStr<T extends string> = T;
  type AssertNum<T extends number> = T;
  type MultiOk = AssertStr<MultiClass['a']>; // ok: [key: 'a'] ignored
  type MultiBad = AssertNum<MultiClass['a']>; // error: string ~> number
}
