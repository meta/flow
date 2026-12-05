/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict-local
 * @format
 */

import {parse as parseTS} from '@typescript-eslint/parser';
// $FlowExpectedError[cannot-resolve-module]
import prettierConfig from '../../../.prettierrc.json';
import {translateFlowDefToTSDef, translateFlowToTSDef} from '../../src';
import path from 'path';
import {testFixtures} from '../utils/snapshotTestUtils';

// set this to the path of the test to only run that fixture
const ONLY = '';

describe('flowDefToTSDef', () => {
  testFixtures(
    path.resolve(__dirname, 'fixtures'),
    contents => translateFlowDefToTSDef(contents, prettierConfig),
    ONLY,
  );
});

describe('flowDefToTSDef optional members include undefined', () => {
  // Flow optional members permit `undefined`, so the faithful translation adds
  // an explicit `| undefined`.
  test('adds `| undefined` to optional members', async () => {
    const source = [
      'export type Foo = {',
      '  plain?: number,',
      '  union?: number | string,',
      '  nullable?: ?number,',
      '  fn?: () => void,',
      '  required: number,',
      '};',
      '',
    ].join('\n');
    const result = await translateFlowDefToTSDef(source, prettierConfig);

    expect(result).toContain('plain?: number | undefined;');
    expect(result).toContain('union?: number | string | undefined;');
    expect(result).toContain('fn?: (() => void) | undefined;');
    // Already-nullable members keep their existing `undefined` (not doubled).
    expect(result).toContain('nullable?: null | undefined | number;');
    expect(result).not.toContain('| undefined | undefined');
    // Required members are untouched.
    expect(result).toContain('required: number;');
  });
});

describe('flowDefToTSDef TypeScript-compatible syntax', () => {
  // Readonly arrays and tuples retain their operator rather than losing the type.
  test.each([
    'type T = readonly string[];',
    'type T = readonly [string, number];',
  ])('preserves readonly types: %s', async source => {
    await expect(
      translateFlowDefToTSDef(source, prettierConfig),
    ).resolves.toContain(source); // OK
  });

  // Initializer-only fields need a diagnostic rather than a null dereference.
  test('reports object type properties without an annotation', async () => {
    await expect(
      translateFlowDefToTSDef(
        'declare class Fields { initialized = 1; }',
        prettierConfig,
      ),
    ).rejects.toThrow('Object type property is missing its type'); // ERROR
  });

  test('preserves mapped names', async () => {
    await expect(
      translateFlowDefToTSDef(
        'type Mapped<O> = {[K in keyof O as `get${K}`]: O[K]};',
        prettierConfig,
      ),
    ).resolves.toContain(
      'type Mapped<O> = {[K in keyof O as `get${K}`]: O[K]};',
    );
  });

  test('preserves optional tuple elements', async () => {
    await expect(
      translateFlowDefToTSDef('type Tuple = [string?];', prettierConfig),
    ).resolves.toContain('type Tuple = [string?];');
  });

  test('preserves constructor types', async () => {
    await expect(
      translateFlowDefToTSDef(
        'type Constructor = new (x: string) => Result;',
        prettierConfig,
      ),
    ).resolves.toContain('type Constructor = new (x: string) => Result;');
  });

  test('preserves abstract constructor types', async () => {
    await expect(
      translateFlowDefToTSDef(
        'type AbstractConstructor = abstract new (x: string) => Result;',
        prettierConfig,
      ),
    ).resolves.toContain(
      'type AbstractConstructor = abstract new (x: string) => Result;',
    );
  });

  test('preserves inline type exports', async () => {
    await expect(
      translateFlowDefToTSDef('declare export {type Foo};', prettierConfig),
    ).resolves.toContain('export {type Foo};');
  });

  test('recovers from unsupported bigint enums', async () => {
    await expect(
      translateFlowDefToTSDef(
        'declare enum E of bigint { A = 1n }',
        prettierConfig,
      ),
    ).resolves.toContain('Unsupported feature: Translating "bigint enums"');
  });

  test('translates string-literal enum member names', async () => {
    await expect(
      translateFlowDefToTSDef(
        "declare enum E { 'a-b' = 'x', 'c-d' = 'y' }",
        prettierConfig,
      ),
    ).resolves.toContain("declare enum E {\n  'a-b' = 'x',\n  'c-d' = 'y',\n}");
  });

  test('translates defaulted string-literal enum member names', async () => {
    await expect(
      translateFlowDefToTSDef("declare enum E { 'a-b', C }", prettierConfig),
    ).resolves.toContain("declare enum E {\n  'a-b' = 'a-b',\n  C = 'C',\n}");
  });

  test('translates qualified class implements', async () => {
    await expect(
      translateFlowDefToTSDef(
        'declare class C implements NS.I {}',
        prettierConfig,
      ),
    ).resolves.toContain('declare class C implements NS.I {}');
  });

  test('translates declare export namespace specifiers', async () => {
    await expect(
      translateFlowDefToTSDef(
        "declare export * as NS from 'module';",
        prettierConfig,
      ),
    ).resolves.toContain("export * as NS from 'module';");
  });

  test('translates declare export interface and type alias', async () => {
    const result = await translateFlowDefToTSDef(
      'declare export interface I {}\ndeclare export type T = string;',
      prettierConfig,
    );

    expect(result).toContain('export interface I {}');
    expect(result).toContain('export type T = string;');
  });
});

describe('flowToTSDef default export doc comments', () => {
  test('moves documentation to the synthetic default export', async () => {
    const result = await translateFlowToTSDef(
      `'use strict';
       /** Foo documentation */
       function Foo(): void {}
       export default Foo;`,
      prettierConfig,
      {defaultExportDocPlacement: 'export'},
    );

    expect(result.split('Foo documentation')).toHaveLength(2);
    expect(result).toContain(
      `declare function Foo(): void;
/** Foo documentation */
declare const $$EXPORT_DEFAULT_DECLARATION$$: typeof Foo;`,
    );
  });
});

describe.each([
  ['Flow definitions', translateFlowDefToTSDef],
  ['Flow source', translateFlowToTSDef],
])('%s Class<T> utility type', (_name, translate) => {
  test.each([
    ['Class<Shape>', 'new (...args: any[]) => Shape'],
    ['Class<unknown>', 'new (...args: any[]) => unknown'],
    ['Class<mixed>', 'new (...args: any[]) => unknown'],
    ['Class<any>', 'new (...args: any[]) => any'],
    ['Class<{...}>', 'new (...args: any[]) => {}'],
    ['Class<interface {}>', 'new (...args: any[]) => {}'],
    ['Class<Shape | Other>', 'new (...args: any[]) => Shape | Other'],
    ['Class<Shape & Other>', 'new (...args: any[]) => Shape & Other'],
    ['Class<() => void>', 'new (...args: any[]) => () => void'],
    [
      'Class<Class<unknown>>',
      'new (...args: any[]) => new (...args: any[]) => unknown',
    ],
    ['Class<typeof val>', 'new (...args: any[]) => typeof val'],
    [
      "Class<import('./mod').Shape>",
      "new (...args: any[]) => import('./mod').Shape",
    ],
    [
      'Class<Shape | Other> | Other',
      '(new (...args: any[]) => Shape | Other) | Other',
    ],
    ['Class<unknown> & Other', '(new (...args: any[]) => unknown) & Other'],
    ['?Class<unknown>', 'null | undefined | (new (...args: any[]) => unknown)'],
    [
      '{ctor?: Class<unknown>}',
      '{ctor?: (new (...args: any[]) => unknown) | undefined}',
    ],
    ['Class<unknown>[]', '(new (...args: any[]) => unknown)[]'],
  ])('translates %s', async (flowType, expectedTS) => {
    const source = `declare class Shape {}\ndeclare class Other {}\ndeclare const val: number;\nexport type Of = ${flowType};\n`;
    const result = await translate(source, prettierConfig);
    expect(result).toContain(`export type Of = ${expectedTS};`);
    parseTS(result, {loc: true, range: true, sourceType: 'module'});
  });

  test('retains non-exported dependencies inside Class<T>', async () => {
    const source =
      'declare class Shape {}\ndeclare class Other {}\nexport type Of = Class<Shape | Other>;\n';
    const result = await translate(source, prettierConfig);
    expect(result).toContain('declare class Shape {}');
    expect(result).toContain('declare class Other {}');
    expect(result).toContain(
      'export type Of = new (...args: any[]) => Shape | Other;',
    );
    parseTS(result, {loc: true, range: true, sourceType: 'module'});
  });

  test('translates Class<infer U> inside conditional types', async () => {
    const source =
      'declare class Shape {}\nexport type Unwrap<T> = T extends Class<infer U> ? U : never;\nexport type UnwrapBounded<T> = T extends Class<infer U extends Shape> ? U : never;\n';
    const result = await translate(source, prettierConfig);
    expect(result).toContain(
      'export type Unwrap<T> = T extends new (...args: any[]) => infer U ? U : never;',
    );
    expect(result).toContain(
      `export type UnwrapBounded<T> = T extends (new (
  ...args: any[]
) => infer U extends Shape)
  ? U
  : never;`,
    );
    parseTS(result, {loc: true, range: true, sourceType: 'module'});
  });

  test('recovers from unsupported type arguments in Class<T>', async () => {
    const result = await translate(
      'export type Of = Class<empty>;\n',
      prettierConfig,
    );
    expect(result).toContain('export type Of = new (...args: any[]) =>');
    expect(result).toContain('Unsupported feature: Translating "empty type"');
    parseTS(result, {loc: true, range: true, sourceType: 'module'});
  });

  test.each([
    'export type Of = Class;\n',
    'export type Of = Class<Shape, Other>;\n',
  ])('rejects invalid Class<T> arity: %s', async source => {
    await expect(
      translate(
        `declare class Shape {}\ndeclare class Other {}\n${source}`,
        prettierConfig,
      ),
    ).rejects.toThrow();
  });
});
