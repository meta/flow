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

import type {ParserOptions} from 'flow-parser';

import * as FlowParser from 'flow-parser';
import * as OxcBasedCompat from 'flow-parser/oxc-based-compat';
import {cleanASTForSnapshot} from '../__test_utils__/parse';

function normalizeAst(
  code: string,
  parser: Readonly<{parse: typeof FlowParser.parse, ...}>,
  opts?: ParserOptions,
): unknown {
  const ast = parser.parse(code, {flow: 'all', ...opts, babel: false});
  return cleanASTForSnapshot(ast);
}

describe('flow-parser/oxc-based-compat', () => {
  test('mirrors flow-parser public API surface exactly', () => {
    const mainKeys = Object.keys(FlowParser).sort();
    const compatKeys = Object.keys(OxcBasedCompat).sort();
    expect(compatKeys).toEqual(mainKeys);

    expect(OxcBasedCompat.FlowVisitorKeys).toBe(FlowParser.FlowVisitorKeys);
    expect(OxcBasedCompat.SimpleTraverser).toBe(FlowParser.SimpleTraverser);
    expect(OxcBasedCompat.SimpleTransform).toBe(FlowParser.SimpleTransform);
    expect(OxcBasedCompat.ParserOptionsKeys).toBe(FlowParser.ParserOptionsKeys);
    expect(Object.keys(OxcBasedCompat.Transforms).sort()).toEqual(
      Object.keys(FlowParser.Transforms).sort(),
    );
  });

  test.each([
    [
      'literals and arrays',
      `
        null;
        10;
        0.5;
        "str";
        true;
        /foo/g;
        42n;
        const a = [1, , 2];
        const b = [1,];
        const c = [1, ,];
      `,
      undefined,
    ],
    [
      'directives, functions, rest params, default params, this param',
      `
        'use strict';
        function f(this: Foo, a: number = 1, b?: string, ...rest: Array<number>): void {
          return;
        }
        const g = async <T extends string>(x: T): Promise<T> => x;
      `,
      undefined,
    ],
    [
      'optional chaining and tagged templates',
      `
        const x = a?.b.c?.(1);
        const y = tag\`hello \${x}\`;
        const z = tag<number>\`hello\`;
      `,
      undefined,
    ],
    [
      'JSX and JSX entities',
      `
        const el = <Foo<number> a="x &amp; y" b={1} {...props}>c &amp; d<></></Foo>;
      `,
      undefined,
    ],
    [
      'Flow type annotations and primitives',
      `
        type A = any | mixed | unknown | empty | never | void | undefined | null;
        type B = boolean | number | string | symbol | bigint | object | intrinsic;
        type C = ?string & Array<number> & number[] & Obj['k'] & Obj?.['k'];
        type D = keyof O | unique symbol | readonly number[];
        type E = 1 | -1 | 1n | -1n | true | "hi" | \`a-\${string}\`;
        type F = typeof x | typeof x.y | typeof import("m").z;
        type G = import("m") | import("m").Foo<number>;
        type H<T> = T extends Array<infer U> ? U : never;
      `,
      undefined,
    ],
    [
      'function, hook, and component types',
      `
        type F = <T>(this: Foo, a: number, b?: string, ...rest: boolean[]) => void;
        type H = hook <T>(x: number, ...r: string[]) => boolean;
        type C = component <T>(a: string, b?: number, ...rest: Props) renders? Bar;
      `,
      undefined,
    ],
    [
      'tuples, object types, interfaces, and mapped types',
      `
        type T1 = [number, a: number, b?: string, ...c: boolean[]];
        type T2 = [number, string?];
        type T3 = [number, ...];
        type O1 = { a: number, ...B };
        type O2 = { a: number, ... };
        type M1 = { [K in keyof O]+?: O[K] };
        type M2 = { -readonly [K in keyof O]: O[K] };
        type M3 = { readonly [K in keyof O]: O[K] };
        type M4 = { +readonly [K in keyof O as string]-?: O[K] };
        interface I extends Base<number> {
          m(): void;
          get a(): number;
          set a(v: number): void;
          readonly d: boolean;
          [k: string]: number;
          (x: number): string;
        }
      `,
      undefined,
    ],
    [
      'opaque types, enums, and type casts',
      `
        opaque type A = number;
        opaque type B: string = "a";
        opaque type C super number extends mixed = number;
        declare opaque type D: string;
        enum E1 { A, B }
        enum E2 of number { A = 1, B = 2 }
        enum E3 of bigint { A = 1n }
        enum E4 of symbol { A, ... }
        const c2 = x as number;
        const c3 = x as const;
        const c4 = x satisfies number;
        const c5 = x!;
      `,
      undefined,
    ],
    [
      'components and hooks',
      `
        component Comp<T>(a: T, b as {c}: T = 1, ...rest: Props) renders Bar {
          return <div />;
        }
        declare component DComp(a: string, b?: number, ...rest: Props) renders Bar;
        hook useThing<W>(x: W): W {
          return x;
        }
        declare hook useDecl(x: number): string;
      `,
      undefined,
    ],
    [
      'match expressions and statements',
      `
        const x = match (v) {
          1 => 0,
          -1 => 0,
          "a" => 0,
          Foo => 0,
          Foo.Bar => 0,
          const a if (a) => a,
          {a: const b, c: 1, ...const r} => b,
          [1, ...const r] => r,
          Foo { a: 1, ... } => 0,
          1 | 2 => 0,
          1 as const y => y,
          1 as z => z,
          _ => 0,
        };
        match (x) {
          const s => { s; }
        }
      `,
      undefined,
    ],
    [
      'classes, abstract members, parameter properties, and declare class',
      `
        abstract class C {
          abstract p: number;
          abstract m(x: number): void;
          declare d: string;
          override o: number = 1;
          public readonly r: number = 1;
          x!: number;
          constructor(public readonly a: number = 1, private b?: string) {}
          m2(): void;
          m2() {}
        }
        declare class DC<T> extends Base<T> implements I1 {
          #priv;
          static a: number;
          get x(): number;
          set x(v: number): void;
          m(a: string): void;
          [k: string]: number;
          (x: number): string;
        }
      `,
      undefined,
    ],
    [
      'imports, exports, and declare exports',
      `
        import type { A } from "m";
        import { type B, C } from "m";
        export type T = number;
        export interface I {}
        export opaque type O = number;
        export default interface D {}
        export { type A, B };
        export type { C };
        declare export function f(): void;
        declare export var v: number;
        declare export type DT = number;
        declare export opaque type DO: number;
        declare export interface DI {}
        declare export class DC {}
        declare export enum DE { A }
        declare export component DComp();
        declare export hook useDH(): void;
        declare export default number;
        declare export * from "m";
        declare export * as ns from "m";
        declare export { a, b } from "m";
      `,
      undefined,
    ],
    [
      'declare module, namespace, and global',
      `
        declare module "foo" {
          declare var x: number;
          declare module.exports: number;
        }
        declare module HasteMod {
          declare var y: string;
        }
        declare namespace NS {
          declare var z: boolean;
        }
        declare global {
          interface GlobalI {}
        }
      `,
      undefined,
    ],
    [
      'type predicates',
      `
        declare function f(x: mixed): x is string;
        declare function g(x: mixed): implies x is string;
        declare function h(x: mixed): asserts x is string;
        declare function k(x: mixed): asserts x;
      `,
      undefined,
    ],
    [
      'TS import-equals and export assignment',
      `
        import A = require("a");
        export import B = require("b");
        export = A;
      `,
      {sourceFilename: 'test.ts'},
    ],
    [
      'ambient .d.ts file',
      `
        export function f(): void;
        export const x: number;
        export class C {}
        export interface I {}
        export type T = number;
        export enum E { A }
        export * from "m";
        export default function g(): void;
        function h(): void;
        const y: number;
        const z = 1;
        class D {}
        namespace N { function k(): void; }
      `,
      {sourceFilename: 'test.d.ts'},
    ],
    [
      'non-ambient .js.flow declarations and function bodies',
      `
        function f() { let x = 1; return x; }
        const y = 2;
        class C { m() { let z = 3; return z; } }
        declare function g(): void;
      `,
      {sourceFilename: 'test.js.flow'},
    ],
    [
      'bool keyword, unnamed Flow indexers, construct signatures, and lenient tagged templates',
      `
        let flag: bool = true;
        type Idx = {
          [string]: unknown,
          readonly [number]: void,
          [string | number]: boolean,
          [Foo.Bar]: number,
          ['a']: string,
          [1]: number,
          [Symbol.iterator](): void,
          readonly: string,
        };
        type Ctor = { new (x: number): Foo };
        interface ICtor { new <U>(x: U): Foo<U>; }
        declare class DC {
          static readonly [string]: number;
        }
        type MappedComma<T> = {
          [K in keyof T]: T[K],
        };
        const raw1 = tag\`a\\nb\\20c\`;
        const raw2 = tag\`\\u{999999}\\xZZ\`;
      `,
      {flow: 'all'},
    ],
    [
      'TypeScript computed property signatures stay computed properties',
      `
        type T = {[K]: number, [string]: boolean};
      `,
      {sourceFilename: 'computed.ts'},
    ],
    [
      'adversarial edge cases: object/typeof/generic/bigint indexers, mixin extends, internal slots, anonymous & destructuring callable params, single-member unions, parens, and ambient rules',
      `
        type Idx2 = {
          [object]: number,
          [typeof Foo]: number,
          [typeof Foo.bar]: number,
          [Array<string>]: number,
          [1n]: number,
          [-1n]: number,
        };
        declare class Mix1 extends Mixin<number>(Base<string>) {}
        declare class Mix2 extends M1(M2(Base)) {}
        declare class Slots {
          [[foo]]: T;
          static [[bar]]?: T;
          [[baz]](): T;
        }
        type FnAnon = (string, number, ...boolean) => void;
        type FnAnonTup = (...[number, string]) => void;
        type ObjAnon = { m(string): void, (number): void, new (boolean): Foo };
        declare class AnonThis { fn(this): void; constructor(x: number); method(); }
        interface DestrRest { m(...[x]: [number]): void; }
        type TofImp = typeof import('m').A.B<Arg>;
        type LabeledRo = [readonly: string, writeonly?: number];
        const arrParen = [(1),];
        type TupParen = [(number), ...];
        type MapParen<T> = { [K in keyof T]: (T[K]), };
        type InexactComma = { ..., };
        type InexactSemi = { ...; };
        type SingleUnion = | number;
        type SingleInter = & string;
        declare namespace N { var x: number; class C {} }
        export declare var edv: number;
        declare export namespace DEN {}
      `,
      {flow: 'all'},
    ],
    [
      'TypeScript destructuring function type params',
      `
        type F = ({a, b}: {a: number, b: string}) => void;
      `,
      {sourceFilename: 'edge.ts'},
    ],
    [
      'd.ts ambient export const with init and export default class',
      `
        export const initialized = 1;
        export default class C {}
      `,
      {sourceFilename: 'exports.d.ts'},
    ],
    [
      'd.ts anonymous export default class and shorthand ambient module',
      `
        export default class {}
        declare module 'untyped';
      `,
      {sourceFilename: 'anon.d.ts'},
    ],
  ])('matches flow-parser ESTree AST for %s', (_name, code, opts) => {
    const compatAst = normalizeAst(code, OxcBasedCompat, opts);
    const legacyAst = normalizeAst(code, FlowParser, opts);
    expect(compatAst).toEqual(legacyAst);
  });

  test('keeps bool/mixed/empty as GenericTypeAnnotation and implies parameter name in TypeScript files', () => {
    const ast = OxcBasedCompat.parse(
      'type bool = 1; type mixed = 2; type empty = 3; export type T = [bool, mixed, empty]; function f(implies: unknown): implies is string { return true; }',
      {sourceFilename: 'keywords.ts'},
    );
    const expDecl = ast.body[3];
    expect(expDecl.type).toBe('ExportNamedDeclaration');
    if (
      expDecl.type === 'ExportNamedDeclaration' &&
      expDecl.declaration != null &&
      expDecl.declaration.type === 'TypeAlias' &&
      expDecl.declaration.right.type === 'TupleTypeAnnotation'
    ) {
      expect(expDecl.declaration.right.elementTypes.map(t => t.type)).toEqual([
        'GenericTypeAnnotation',
        'GenericTypeAnnotation',
        'GenericTypeAnnotation',
      ]);
    } else {
      throw new Error('Unexpected AST shape for TS keywords test');
    }
    const fnDecl = ast.body[4];
    const fnRet =
      fnDecl.type === 'FunctionDeclaration'
        ? fnDecl.returnType?.typeAnnotation
        : null;
    if (fnRet != null && fnRet.type === 'TypePredicate') {
      expect(fnRet.kind).toBeNull();
      expect(fnRet.parameterName.name).toBe('implies');
    } else {
      throw new Error('Unexpected AST shape for TS implies param test');
    }
  });

  test('computes MatchAsPattern MatchBindingPattern range covering const/let/var', () => {
    const code = 'const r = match (x) { 1 as const y => y };';
    const ast = OxcBasedCompat.parse(code, {flow: 'all'});
    const decl = ast.body[0];
    const matchInit =
      decl.type === 'VariableDeclaration' ? decl.declarations[0].init : null;
    const firstPat =
      matchInit != null && matchInit.type === 'MatchExpression'
        ? matchInit.cases[0].pattern
        : null;
    if (firstPat != null && firstPat.type === 'MatchAsPattern') {
      const target = firstPat.target;
      expect(target.type).toBe('MatchBindingPattern');
      expect(code.slice(target.range[0], target.range[1])).toBe('const y');
    } else {
      throw new Error('Unexpected AST shape for MatchAsPattern test');
    }
  });

  test('matches exact loc and range for variances, object type members, function type params, indexers, mapped types, and component params', () => {
    const cases: ReadonlyArray<Readonly<[string, ?string]>> = [
      [
        'export type A = {readonly a: string, readonly [string]: void, readonly: number};',
        'loc-test.js',
      ],
      [
        'class C { static readonly a: number = 1; public writeonly b = () => {}; }',
        'loc-test.js',
      ],
      ['type M1<T> = {+readonly [K in keyof T]: T[K],};', 'loc-test.js'],
      ['type M2<T> = {-readonly [K in keyof T]: T[K];};', 'loc-test.js'],
      ['type P<in out A, in B, out C> = A;', 'loc-test.js'],
      ['type Tup = [readonly a: string, writeonly b: number];', 'loc-test.js'],
      [
        'type Fn = (value: string, opt?: number, ...rest: Array<boolean>) => void;',
        'loc-test.js',
      ],
      [
        'type Obj = { a: string, b(): void, [key: string]: number, new (x: number): Foo };',
        'loc-test.js',
      ],
      [
        'component Comp(label: string, action?: () => void, opt: number = 1, ...props: Props) { return null; }',
        'loc-test.js',
      ],
      ['function f(x: number = 1, ...rest: Array<string>) {}', 'loc-test.js'],
      ["type B = import('bar').baz;", 'loc-test.js'],
      ["type TB = typeof import('bar').baz;", 'loc-test.js'],
      ['declare function foo(): void;', 'loc-test.js'],
      ['declare export default function foo(): void;', 'loc-test.js'],
      [
        'class A { constructor(public readonly errorType?: string) {} }',
        'loc-test.js',
      ],
      ['declare class A<T> extends B<T> {}', 'loc-test.js'],
      [
        'declare class C { constructor(x: number): void; m(x: number): void; mOpt?(): void; static m2<T>(x: T): T; get g(): number /* c */ ; set g(v: number): void; static get sg(): string; [Symbol.iterator](): Iterator<number>; [[slot]](): boolean; static [[sslot]](): void; (x: number): string; static (): number; }',
        'loc-test.js',
      ],
      [
        'declare abstract class AC { abstract m(): void; public override m2(): void; }',
        'loc-test.js',
      ],
      ['type FC = (a /* c */ ?: number) => void;', 'loc-test.js'],
      ['type OC = { a: number /* c */ , };', 'loc-test.js'],
      ['class Foo { method(x: number): void; }', 'loc-test.js'],
      ['declare export * as ns from "m";', 'loc-test.js'],
      ["declare module 'untyped';", 'loc-test.d.ts'],
    ];
    for (const [code, sourceFilename] of cases) {
      const opts = {
        flow: 'all' as const,
        enableExperimentalComponentSyntax: true,
        sourceFilename: sourceFilename ?? 'loc-test.js',
      };
      const compat = OxcBasedCompat.parse(code, opts);
      const legacy = FlowParser.parse(code, opts);
      expect(compat.body).toEqual(legacy.body);
      expect(compat.loc).toEqual(legacy.loc);
      expect(compat.range).toEqual(legacy.range);
    }
  });

  test('produces matching loc, range, comments, tokens, interpreter, docblock, and sourceType', () => {
    const code = `#!/usr/bin/env node\n/** @flow */\nconst r = /foo/g; // end\n`;
    const opts = {tokens: true, sourceFilename: 'sample.js'};
    const compat = OxcBasedCompat.parse(code, opts);
    const legacy = FlowParser.parse(code, opts);

    expect(compat.range).toEqual(legacy.range);
    expect(compat.loc).toEqual(legacy.loc);
    expect(compat.sourceType).toBe(legacy.sourceType);
    expect(compat.interpreter).toEqual(legacy.interpreter);
    expect(compat.comments).toEqual(legacy.comments);
    expect(compat.tokens).toEqual(legacy.tokens);
    expect(compat.docblock).toEqual(legacy.docblock);
    // ESTree nodes must not leak Oxc `start` / `end` properties.
    expect('start' in compat).toBe(false);
    expect('end' in compat).toBe(false);
    expect('start' in compat.body[0]).toBe(false);
    expect('end' in compat.body[0]).toBe(false);
    expect('start' in compat.comments[0]).toBe(false);
    expect(compat.tokens != null && 'start' in compat.tokens[0]).toBe(false);
  });

  test('delegates babel: true to oxc-based Babel 7 output', () => {
    const file = OxcBasedCompat.parse('const x: number = 1;', {
      flow: 'all',
      babel: true,
    });
    expect(file.type).toBe('File');
    expect(file.program.type).toBe('Program');
    expect(file.program.body[0].type).toBe('VariableDeclaration');
  });
});
