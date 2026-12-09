/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

// Mutual class+namespace cycle where an interface in one namespace extends a
// member of the other class+namespace (the ESLint/Linter shape).
export class Linter {
  defineParser(name: string, parser: Linter.Parser): void;
}
export namespace Linter {
  type ESTreeParser = ESLint.ObjectMetaProperties &
    ({parse(text: string): number} | {parseForESLint(text: string): string});
  type Parser = ESTreeParser;
  interface Processor extends ESLint.ObjectMetaProperties {
    supportsAutofix?: boolean;
  }
  interface RulesRecord {}
}
export class ESLint {
  findConfigFile(): string;
}
export namespace ESLint {
  interface Environment {
    globals?: Linter.RulesRecord;
  }
  interface ObjectMetaProperties {
    name?: string;
    clone(): this;
  }
  interface Plugin extends ObjectMetaProperties {
    processors?: {[key: string]: Linter.Processor};
  }
}

// Namespace before class with self-qualified extends.
export namespace C {
  export interface Base {
    name?: string;
    clone(): this;
  }
  export interface Child extends C.Base {
    x: number;
  }
}
export class C {
  c: C.Child;
}

// Namespace before function with self-qualified extends.
export namespace f {
  export interface Base {
    clone(): this;
  }
  export interface Child extends f.Base {
    x: number;
  }
}
export function f(): f.Child;

// Import alias to another namespace in a cycle.
export namespace AliasA {
  export import B = AliasC;
  export interface Child extends B.Base {
    x: number;
  }
}
export namespace AliasC {
  export interface Base {
    clone(): this;
  }
  export interface UsesA {
    c: AliasA.Child;
  }
}

// Mutual extends through a namespace (also exercises type_sig_merge).
export namespace MutualNS {
  export interface A extends MutualNS.B {
    a: number;
  }
  export interface B extends MutualNS.A {
    b: string;
  }
}

// Missing member of an enclosing namespace must report prop-missing, not an internal error.
export namespace MissingNS {
  export interface Child extends MissingNS.Missing {
    x: number;
  }
}

// Dual value+type export: `import {DualFoo}` in extends must resolve the interface, not the const.
export interface DualFoo {
  a: number;
  self(): this;
}
export declare const DualFoo: {new (): DualFoo};
