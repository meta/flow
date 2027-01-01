/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict-local
 * @format
 */

'use strict';

import type {Scope} from '../src';

import {DefinitionType, parseForESLint, ScopeType, VisitorKeys} from '../src';
import {verifyHasScopes} from '../__test_utils__/verifyHasScopes';

const OXC_OPTS = {useOxcParser: 'oxc-based' as const};
const OXC_COMPAT_OPTS = {useOxcParser: 'oxc-based-compat' as const};

function references(scope: Scope) {
  return scope.through.map(reference => ({
    name: reference.identifier.name,
    type: reference.isTypeReference,
    value: reference.isValueReference,
  }));
}

describe('useOxcParser option', () => {
  test('defaults to oxc-based-compat and supports oxc-based', () => {
    const defaultRes = parseForESLint('type T = number;');
    expect(defaultRes.ast.body[0].type).toBe('TypeAlias');
    expect(defaultRes.visitorKeys).toBe(VisitorKeys);
    expect(defaultRes.visitorKeys.TypeAlias).toBeDefined();
    expect(defaultRes.ast.body[0].parent).toBe(defaultRes.ast);
    expect(defaultRes.ast.tokens).toMatchObject([
      {type: 'Identifier', value: 'type'},
      {type: 'Identifier', value: 'T'},
      {type: 'Punctuator', value: '='},
      {type: 'Identifier', value: 'number'},
      {type: 'Punctuator', value: ';'},
    ]);

    const compat = parseForESLint('type T = number;', OXC_COMPAT_OPTS);
    expect(compat.ast.body[0].type).toBe('TypeAlias');
    expect(compat.visitorKeys).toBe(defaultRes.visitorKeys);
    expect(compat.ast.body[0].parent).toBe(compat.ast);
    expect(compat.ast.tokens).toMatchObject([
      {type: 'Identifier', value: 'type'},
      {type: 'Identifier', value: 'T'},
      {type: 'Punctuator', value: '='},
      {type: 'Identifier', value: 'number'},
      {type: 'Punctuator', value: ';'},
    ]);

    const oxc = parseForESLint('type T = number;', OXC_OPTS);
    expect(oxc.ast.body[0].type).toBe('TSTypeAliasDeclaration');
    expect(oxc.visitorKeys.TSTypeAliasDeclaration).toBeDefined();
    expect(oxc.ast.body[0].parent).toBe(oxc.ast);
    expect(oxc.ast.tokens).toMatchObject([
      {type: 'Identifier', value: 'type'},
      {type: 'Identifier', value: 'T'},
      {type: 'Punctuator', value: '='},
      {type: 'Identifier', value: 'number'},
      {type: 'Punctuator', value: ';'},
    ]);

    for (const badMode of ['off', 'invalid']) {
      expect(() =>
        parseForESLint('const x = 1;', {
          // $FlowExpectedError[incompatible-type] runtime validation test
          useOxcParser: badMode,
        }),
      ).toThrow(
        'useOxcParser option must be "oxc-based" or "oxc-based-compat" if set',
      );
    }
  });

  test('oxc-based-compat produces Flow-ESTree AST and matching scopes', () => {
    const code = `
      type Props = {x: number};
      component Comp<T>(a: T, b as {c}: T = 1, ...rest: Props) renders T {
        return a ?? c ?? rest;
      }
      hook useThing<W>(x: W): W {
        return x;
      }
      const out = match (x) {
        const a if (a) => a,
        _ => 0,
      };
    `;
    const defaultRes = parseForESLint(code);
    const compat = parseForESLint(code, OXC_COMPAT_OPTS);
    const expectedStmtTypes = [
      'TypeAlias',
      'ComponentDeclaration',
      'HookDeclaration',
      'VariableDeclaration',
    ];
    const expectedScopeTypes = [
      'global',
      'module',
      'component',
      'hook',
      'match-case',
      'match-case',
    ];
    const expectedVars = [
      [],
      [
        ['Props', 1],
        ['Comp', 0],
        ['useThing', 0],
        ['out', 1],
      ],
      [
        ['T', 3],
        ['a', 1],
        ['c', 2],
        ['rest', 1],
      ],
      [
        ['W', 2],
        ['x', 1],
      ],
      [['a', 2]],
      [],
    ];
    expect(defaultRes.ast.body.map(s => s.type)).toEqual(expectedStmtTypes);
    expect(compat.ast.body.map(s => s.type)).toEqual(expectedStmtTypes);
    expect(defaultRes.scopeManager.scopes.map(s => s.type)).toEqual(
      expectedScopeTypes,
    );
    expect(compat.scopeManager.scopes.map(s => s.type)).toEqual(
      expectedScopeTypes,
    );
    expect(
      defaultRes.scopeManager.scopes.map(s =>
        s.variables.map(v => [v.name, v.references.length]),
      ),
    ).toEqual(expectedVars);
    expect(
      compat.scopeManager.scopes.map(s =>
        s.variables.map(v => [v.name, v.references.length]),
      ),
    ).toEqual(expectedVars);
  });

  test('oxc-based-compat formats parse errors for ESLint and honors flow option and filePath', () => {
    expect(() => parseForESLint('const = 1')).toThrow(
      expect.objectContaining({
        lineNumber: 1,
        column: 6,
      }),
    );

    expect(() =>
      parseForESLint('const x: number = 1;', {
        flow: 'require-pragma',
      }),
    ).toThrow();

    expect(() =>
      parseForESLint('// @flow\nconst x: number = 1;', {
        flow: 'require-pragma',
      }),
    ).not.toThrow();

    const defaultTsRes = parseForESLint('export const y = <const>[1, 2];', {
      filePath: 'a.ts',
    });
    expect(defaultTsRes.ast.body[0].type).toBe('ExportNamedDeclaration');
    expect(defaultTsRes.scopeManager.scopes[0].through).toEqual([]);

    const explicitTsRes = parseForESLint('export const y = <const>[1, 2];', {
      ...OXC_COMPAT_OPTS,
      filePath: 'a.ts',
    });
    expect(explicitTsRes.ast.body[0].type).toBe('ExportNamedDeclaration');
    expect(explicitTsRes.scopeManager.scopes[0].through).toEqual([]);
  });

  test('formats parse errors for ESLint and honors flow option', () => {
    expect(() => parseForESLint('const = 1', OXC_OPTS)).toThrow(
      expect.objectContaining({
        lineNumber: 1,
        column: 6,
      }),
    );

    expect(() =>
      parseForESLint('const x: number = 1;', {
        ...OXC_OPTS,
        flow: 'require-pragma',
      }),
    ).toThrow();

    expect(() =>
      parseForESLint('// @flow\nconst x: number = 1;', {
        ...OXC_OPTS,
        flow: 'require-pragma',
      }),
    ).not.toThrow();
  });

  test('visitor key order for control flow nodes', () => {
    const {visitorKeys} = parseForESLint('null', OXC_OPTS);
    expect(visitorKeys).toMatchObject({
      IfStatement: ['test', 'consequent', 'alternate'],
      ConditionalExpression: ['test', 'consequent', 'alternate'],
      WhileStatement: ['test', 'body'],
      DoWhileStatement: ['body', 'test'],
      ForStatement: ['init', 'test', 'update', 'body'],
      ForInStatement: ['left', 'right', 'body'],
      ForOfStatement: ['left', 'right', 'body'],
      SwitchStatement: ['discriminant', 'cases'],
      TryStatement: ['block', 'handler', 'finalizer'],
      CatchClause: ['param', 'body'],
    });
  });

  test('detects use strict directive in script mode', () => {
    const strict = parseForESLint("'use strict';\nfoo = 1;", {
      ...OXC_OPTS,
      sourceType: 'script',
    });
    expect(strict.scopeManager.scopes[0].isStrict).toBe(true);

    const sloppy = parseForESLint('foo = 1;', {
      ...OXC_OPTS,
      sourceType: 'script',
    });
    expect(sloppy.scopeManager.scopes[0].isStrict).toBe(false);
  });
});

describe('Oxc AST scope analysis', () => {
  describe('type alias, opaque type, and interface', () => {
    verifyHasScopes(
      `
        type Alias<T> = T;
        opaque type Opaque<U>: number = U;
        interface Iface<V> extends Ns.Base<V> {
          prop: V;
          [k: string]: V;
          method(x: V): V;
        }
        export default interface DefaultI {}
        const x = 1 as Alias<Opaque<Iface<DefaultI>>>;
      `,
      [
        {
          type: ScopeType.Module,
          variables: [
            {name: 'Alias', type: DefinitionType.Type, referenceCount: 1},
            {name: 'Opaque', type: DefinitionType.Type, referenceCount: 1},
            {name: 'Iface', type: DefinitionType.Type, referenceCount: 1},
            {name: 'DefaultI', type: DefinitionType.Type, referenceCount: 1},
            {name: 'x', type: DefinitionType.Variable, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'T', type: DefinitionType.TypeParameter, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'U', type: DefinitionType.TypeParameter, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'V', type: DefinitionType.TypeParameter, referenceCount: 5},
          ],
        },
      ],
      OXC_OPTS,
    );

    test('qualified heritage references only root namespace', () => {
      const {scopeManager} = parseForESLint(
        `
          import * as Ns from 'ns';
          interface I extends Ns.Base {}
          class C implements Ns.Impl {}
        `,
        OXC_OPTS,
      );
      const nsVar = scopeManager.scopes[1].variables[0];
      expect(nsVar.name).toBe('Ns');
      expect(nsVar.references).toHaveLength(2);
      expect(scopeManager.scopes[1].through).toHaveLength(0);
    });
  });

  describe('component and hook declarations', () => {
    verifyHasScopes(
      `
        let def = 0;
        type Props = {x: number};
        component Comp<T>(a: T, b as {c}: T = def, ...rest: Props) renders T {
          return a ?? c ?? rest;
        }
        declare component AmbientComp<U>(p: Props) renders U;
        hook useThing<W>(x: W = def): W {
          return x;
        }
        declare hook useAmbient<Z>(x: Z): Z;
        type CompT = component<K>(p: Props) renders K;
        type HookT = hook<M>(x: M) => M;
      `,
      [
        {
          type: ScopeType.Module,
          variables: [
            {name: 'def', type: DefinitionType.Variable, referenceCount: 3},
            {name: 'Props', type: DefinitionType.Type, referenceCount: 3},
            {
              name: 'Comp',
              type: DefinitionType.ComponentName,
              referenceCount: 0,
            },
            {
              name: 'AmbientComp',
              type: DefinitionType.ComponentName,
              referenceCount: 0,
            },
            {
              name: 'useThing',
              type: DefinitionType.HookName,
              referenceCount: 0,
            },
            {
              name: 'useAmbient',
              type: DefinitionType.HookName,
              referenceCount: 0,
            },
            {name: 'CompT', type: DefinitionType.Type, referenceCount: 0},
            {name: 'HookT', type: DefinitionType.Type, referenceCount: 0},
          ],
        },
        {
          type: ScopeType.Component,
          variables: [
            {name: 'T', type: DefinitionType.TypeParameter, referenceCount: 3},
            {name: 'a', type: DefinitionType.Parameter, referenceCount: 1},
            {name: 'c', type: DefinitionType.Parameter, referenceCount: 2},
            {name: 'rest', type: DefinitionType.Parameter, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'U', type: DefinitionType.TypeParameter, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.Hook,
          variables: [
            {name: 'W', type: DefinitionType.TypeParameter, referenceCount: 2},
            {name: 'x', type: DefinitionType.Parameter, referenceCount: 2},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'Z', type: DefinitionType.TypeParameter, referenceCount: 2},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'K', type: DefinitionType.TypeParameter, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'M', type: DefinitionType.TypeParameter, referenceCount: 2},
          ],
        },
      ],
      OXC_OPTS,
    );
  });

  describe('match expressions and statements', () => {
    verifyHasScopes(
      `
        let tag;
        const out = match (input) {
          const a if (a) => a,
          tag.member => 1,
          {k: const v, ...const rest} => [v, rest],
          [1 as const c, 2 as d] => [c, d],
          _ => 0,
        };
        match (out) {
          const s => { s; }
        }
      `,
      [
        {
          type: ScopeType.Module,
          variables: [
            {name: 'tag', type: DefinitionType.Variable, referenceCount: 1},
            {name: 'out', type: DefinitionType.Variable, referenceCount: 2},
          ],
        },
        {
          type: ScopeType.MatchCase,
          variables: [
            {name: 'a', type: DefinitionType.Variable, referenceCount: 2},
          ],
        },
        {type: ScopeType.MatchCase, variables: []},
        {
          type: ScopeType.MatchCase,
          variables: [
            {name: 'v', type: DefinitionType.Variable, referenceCount: 1},
            {name: 'rest', type: DefinitionType.Variable, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.MatchCase,
          variables: [
            {name: 'c', type: DefinitionType.Variable, referenceCount: 1},
            {name: 'd', type: DefinitionType.Variable, referenceCount: 1},
          ],
        },
        {type: ScopeType.MatchCase, variables: []},
        {
          type: ScopeType.MatchCase,
          variables: [
            {name: 's', type: DefinitionType.Variable, referenceCount: 1},
          ],
        },
        {type: ScopeType.Block, variables: []},
      ],
      OXC_OPTS,
    );
  });

  describe('declare statements, modules, namespaces, enums, and overloads', () => {
    verifyHasScopes(
      `
        declare module 'mod' {
          declare export type T = string;
          declare export var V: T;
          declare export function F(x: T): void;
          declare export hook useH(x: T): void;
          declare export interface I {}
          declare export opaque type O: string;
          declare export enum E { A }
          declare module.exports: T;
        }
        declare namespace NS {
          declare var inner: typeof inner;
        }
        declare global {
          interface GlobalOnly {}
        }
        declare function overloaded(): void;
        declare function overloaded(x: string): string;
        export function overloaded(x?: string) {
          return x;
        }
      `,
      [
        {
          type: ScopeType.Module,
          variables: [
            {
              name: 'NS',
              type: DefinitionType.NamespaceName,
              referenceCount: 0,
            },
            {
              name: 'overloaded',
              type: [
                DefinitionType.FunctionName,
                DefinitionType.FunctionName,
                DefinitionType.FunctionName,
              ],
              referenceCount: 0,
              eslintUsed: true,
            },
          ],
        },
        {
          type: ScopeType.DeclareModule,
          variables: [
            {
              name: 'T',
              type: DefinitionType.Type,
              referenceCount: 4,
              eslintUsed: true,
            },
            {
              name: 'V',
              type: DefinitionType.Variable,
              referenceCount: 0,
              eslintUsed: true,
            },
            {
              name: 'F',
              type: DefinitionType.FunctionName,
              referenceCount: 0,
              eslintUsed: true,
            },
            {
              name: 'useH',
              type: DefinitionType.HookName,
              referenceCount: 0,
              eslintUsed: true,
            },
            {
              name: 'I',
              type: DefinitionType.Type,
              referenceCount: 0,
              eslintUsed: true,
            },
            {
              name: 'O',
              type: DefinitionType.Type,
              referenceCount: 0,
              eslintUsed: true,
            },
            {
              name: 'E',
              type: DefinitionType.Enum,
              referenceCount: 0,
              eslintUsed: true,
            },
          ],
        },
        {
          type: ScopeType.DeclareNamespace,
          variables: [
            {name: 'inner', type: DefinitionType.Variable, referenceCount: 1},
          ],
        },
        {
          type: ScopeType.DeclareNamespace,
          variables: [
            {name: 'GlobalOnly', type: DefinitionType.Type, referenceCount: 0},
          ],
        },
        {
          type: ScopeType.Function,
          variables: [
            {name: 'arguments', type: null, referenceCount: 0},
            {name: 'x', type: DefinitionType.Parameter, referenceCount: 1},
          ],
        },
      ],
      OXC_OPTS,
    );
  });

  describe('mapped types, rest parameter annotations, typeof, tuples, and TS syntax', () => {
    verifyHasScopes(
      `
        type Union = 'a' | 'b';
        type Mapped = {[K in Union as Prefix<K>]: Obj[K]};
      `,
      [
        {
          type: ScopeType.Module,
          variables: [
            {name: 'Union', type: DefinitionType.Type, referenceCount: 1},
            {name: 'Mapped', type: DefinitionType.Type, referenceCount: 0},
          ],
        },
        {
          type: ScopeType.Type,
          variables: [
            {name: 'K', type: DefinitionType.TypeParameter, referenceCount: 2},
          ],
        },
      ],
      OXC_OPTS,
    );

    test('visits rest parameter type annotations and function types without referencing names', () => {
      const {scopeManager} = parseForESLint(
        `
          import type RestT from 'rest';
          import type ThisT from 'this';
          import type TupT from 'tup';
          import val from 'val';
          function f(this: ThisT, ...args: RestT): args is RestT {
            return Boolean(args);
          }
          type Fn = (this: ThisT, ...r: RestT) => [label: TupT];
          type Q = typeof val.prop<TupT>;
          const inst = val<TupT>;
          const sat = val satisfies RestT;
          f;
          export type {Fn, Q};
          export {inst, sat};
        `,
        OXC_OPTS,
      );
      const vars = new Map(
        scopeManager.scopes[1].variables.map(v => [
          v.name,
          v.references.length,
        ]),
      );
      expect(vars.get('RestT')).toBe(4);
      expect(vars.get('ThisT')).toBe(2);
      expect(vars.get('TupT')).toBe(3);
      expect(vars.get('val')).toBe(3);
      expect(
        scopeManager.scopes[1].through.map(r => r.identifier.name),
      ).toEqual(['Boolean']);
    });

    test('handles TS class features and non-null assignment targets', () => {
      const {scopeManager} = parseForESLint(
        `
          abstract class Base {
            abstract prop: PropT;
            abstract method(x: ArgT): RetT;
            declareMethod(y: ArgT): RetT;
            constructor(private readonly s: ServiceT = fallback) {
              s;
            }
          }
          target!! = rhs;
          target!!++;
          Base;
        `,
        OXC_OPTS,
      );
      const classScope = scopeManager.scopes.find(
        s => s.type === ScopeType.Class,
      );
      expect(classScope == null ? null : references(classScope)).toEqual([
        {name: 'PropT', type: true, value: false},
        {name: 'ArgT', type: true, value: false},
        {name: 'RetT', type: true, value: false},
        {name: 'ArgT', type: true, value: false},
        {name: 'RetT', type: true, value: false},
        {name: 'ServiceT', type: true, value: false},
        {name: 'fallback', type: false, value: true},
      ]);

      const moduleThrough = scopeManager.scopes[1].through.filter(
        r => r.identifier.name === 'target' || r.identifier.name === 'rhs',
      );
      expect(
        moduleThrough.map(r => ({
          name: r.identifier.name,
          read: r.isRead(),
          write: r.isWrite(),
        })),
      ).toEqual([
        {name: 'target', read: false, write: true},
        {name: 'rhs', read: true, write: false},
        {name: 'target', read: true, write: true},
      ]);
    });

    test('ambient class extends treats superClass as type reference', () => {
      const {scopeManager} = parseForESLint(
        `
          declare class BlobLike extends Blob {
            constructor(parts: Array<string>): void;
          }
          declare export class Sub extends Ns.Base {}
          export type T = BlobLike;
        `,
        OXC_OPTS,
      );
      const unresolvedValueRefs = scopeManager.scopes[0].through.filter(
        r => r.isValueReference && !r.isTypeReference,
      );
      expect(unresolvedValueRefs.map(r => r.identifier.name)).toEqual([]);
      const unresolvedTypeRefs = scopeManager.scopes[0].through.filter(
        r => r.isTypeReference,
      );
      expect(unresolvedTypeRefs.map(r => r.identifier.name)).toEqual([
        'Blob',
        'Array',
        'Ns',
      ]);
    });

    test('as const and <const> do not emit unresolved const reference', () => {
      const flowRes = parseForESLint(
        'export const x = [1, 2] as const;',
        OXC_OPTS,
      );
      expect(flowRes.scopeManager.scopes[0].through).toEqual([]);

      const tsRes = parseForESLint('export const y = <const>[1, 2];', {
        ...OXC_OPTS,
        filePath: 'a.ts',
      });
      expect(tsRes.scopeManager.scopes[0].through).toEqual([]);
    });

    test('declare module containing import works in script mode', () => {
      const {scopeManager} = parseForESLint(
        `
          declare module 'm' {
            import type {A} from 'a';
            declare export var x: A;
          }
        `,
        {...OXC_OPTS, sourceType: 'script'},
      );
      const declMod = scopeManager.scopes.find(
        s => s.type === ScopeType.DeclareModule,
      );
      expect(declMod != null).toBe(true);
      const aVar = declMod?.variables.find(v => v.name === 'A');
      expect(aVar?.references.length).toBe(1);
    });

    test('TSModuleDeclaration binds TS namespaces and dotted modules, keeps Flow unquoted modules unbound', () => {
      const tsDecl = parseForESLint(
        `
          declare module Foo { export const x: number; }
          declare module A.B { export const y: number; }
          export type T = typeof Foo.x;
          export type U = typeof A.B.y;
        `,
        {...OXC_OPTS, filePath: 'a.d.ts'},
      );
      const tsModVars = new Map(
        tsDecl.scopeManager.scopes[1].variables.map(v => [
          v.name,
          v.references.length,
        ]),
      );
      expect(tsModVars.get('Foo')).toBe(1);
      expect(tsModVars.get('A')).toBe(1);
      expect(tsDecl.scopeManager.scopes[0].through).toEqual([]);

      const tsNonAmbient = parseForESLint(
        `
          module Bar { export const x = 1; }
          export const y = Bar.x;
        `,
        {...OXC_OPTS, filePath: 'a.ts'},
      );
      expect(tsNonAmbient.scopeManager.scopes[0].through).toEqual([]);

      const flowUnquoted = parseForESLint(
        `
          declare module HasteMod { declare export var x: number; }
        `,
        {...OXC_OPTS, filePath: 'a.js'},
      );
      expect(
        flowUnquoted.scopeManager.scopes[1].variables.map(v => v.name),
      ).toEqual([]);
    });

    test('for-of, destructuring, and update targets with TS assertions visit types without writing them', () => {
      const {scopeManager} = parseForESLint(
        `
          type Foo = number;
          type Bar = string;
          export function f(obj: any, arr: any) {
            let x: any, y: any;
            for ((x as Foo) of arr) { void x; }
            ({a: x as Foo, b: [y satisfies Bar]} = obj);
            (obj.p as Foo)++;
            return [x, y];
          }
        `,
        {...OXC_OPTS, filePath: 'a.ts'},
      );
      const modVars = new Map(
        scopeManager.scopes[1].variables.map(v => [
          v.name,
          v.references.length,
        ]),
      );
      expect(modVars.get('Foo')).toBe(3);
      expect(modVars.get('Bar')).toBe(1);
      expect(scopeManager.scopes[0].through).toEqual([]);
    });

    test('TSImportEqualsDeclaration bare id, TSExportAssignment, TSEnumDeclaration sibling refs, TSConditionalType infer, TSMappedType constraint, abstract property and param decorators, ambient class indexer, and hook this param', () => {
      const tsRes = parseForESLint(
        `
          declare namespace A { export type T = number; }
          import B = A;
          export type X = B.T;

          export enum E { First = 1, Second = First + 1 }

          type U = string;
          export type T1 = string extends Array<infer U> ? U : never;
          export type T2 = number extends Array<infer U> ? U : never;
          export type F<T> = [T, U] extends [Array<infer U>, unknown] ? U : U;

          type K = 'a' | 'b';
          export type M = {[K in K]: number};

          declare function dec(...a: any[]): any;
          export abstract class C {
            @dec abstract p: number;
            constructor(@dec public y: number) {
              void y;
            }
            m(@dec x: number): void {
              void x;
            }
          }
        `,
        {...OXC_OPTS, filePath: 'a.ts'},
      );
      const tsVars = new Map(
        tsRes.scopeManager.scopes[1].variables.map(v => [
          v.name,
          v.references.length,
        ]),
      );
      expect(tsVars.get('A')).toBe(1);
      expect(tsVars.get('B')).toBe(1);
      expect(tsVars.get('U')).toBe(2);
      expect(tsVars.get('K')).toBe(1);
      expect(tsVars.get('dec')).toBe(3);
      expect(
        tsRes.scopeManager.scopes[0].through.filter(r => r.isValueReference),
      ).toEqual([]);

      const expAssign = parseForESLint('interface Foo {}\nexport = Foo;', {
        ...OXC_OPTS,
        filePath: 'a.ts',
      });
      expect(
        expAssign.scopeManager.scopes[1].variables[0].references.length,
      ).toBe(1);
      expect(expAssign.scopeManager.scopes[0].through).toEqual([]);

      const flowExtras = parseForESLint(
        `
          type Key = string;
          type Val = number;
          export declare class AmbientMap { [Key]: Val; }
          export hook useH(this: Val, x: number): number { return x; }
        `,
        OXC_OPTS,
      );
      const flowVars = new Map(
        flowExtras.scopeManager.scopes[1].variables.map(v => [
          v.name,
          v.references.length,
        ]),
      );
      expect(flowVars.get('Key')).toBe(1);
      expect(flowVars.get('Val')).toBe(2);
      const hookScope = flowExtras.scopeManager.scopes.find(
        s => s.type === ScopeType.Hook,
      );
      expect(hookScope?.variables.map(v => v.name)).toEqual(['x']);
    });
  });
});
