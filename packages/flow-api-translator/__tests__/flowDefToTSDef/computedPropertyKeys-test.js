/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict-local
 * @format
 */

import {parse as parseFlow} from 'flow-parser';
import {parse as parseTS} from '@typescript-eslint/parser';
import {
  translateFlowDefToTSDef,
  translateFlowToTSDef,
  unstable_translateTSDefToFlowDef,
} from '../../src';
// $FlowExpectedError[cannot-resolve-module]
import prettierConfig from '../../../.prettierrc.json';

describe('computed property keys', () => {
  describe.each([
    ['Flow definitions', translateFlowDefToTSDef],
    ['Flow source', translateFlowToTSDef],
  ])('%s to TypeScript', (_name, translate) => {
    test('well-known symbol methods, accessors, and properties on declare class', async () => {
      const source = `
        declare export default class Collection<out T> implements Iterable<T> {
          [index: number]: T;
          readonly length: number;
          [Symbol.iterator](): IteratorObject<T>;
          [Symbol.asyncIterator](): AsyncIterator<T>;
          [Symbol.dispose](): void;
          [Symbol.asyncDispose](): Promise<void>;
          static get [Symbol.species](): typeof Collection;
          readonly [Symbol.toStringTag]: string;
        }
      `;
      const result = await translate(source, prettierConfig);
      expect(result).toContain('[Symbol.iterator](): IteratorObject<T>;');
      expect(result).toContain('[Symbol.asyncIterator](): AsyncIterator<T>;');
      expect(result).toContain('[Symbol.dispose](): void;');
      expect(result).toContain('[Symbol.asyncDispose](): Promise<void>;');
      expect(result).toContain(
        'static get [Symbol.species](): typeof Collection;',
      );
      expect(result).toContain('readonly [Symbol.toStringTag]: string;');
      expect(result).not.toContain('@@');

      const ast = parseTS(result, {
        loc: true,
        range: true,
        sourceType: 'module',
      });
      expect(ast.body[0]).toMatchObject({
        type: 'ClassDeclaration',
        body: {
          body: expect.arrayContaining([
            expect.objectContaining({
              type: 'MethodDefinition',
              computed: true,
              kind: 'method',
              key: expect.objectContaining({
                type: 'MemberExpression',
                object: expect.objectContaining({name: 'Symbol'}),
                property: expect.objectContaining({name: 'iterator'}),
              }),
            }),
            expect.objectContaining({
              type: 'MethodDefinition',
              computed: true,
              static: true,
              kind: 'get',
              key: expect.objectContaining({
                type: 'MemberExpression',
                object: expect.objectContaining({name: 'Symbol'}),
                property: expect.objectContaining({name: 'species'}),
              }),
            }),
            expect.objectContaining({
              type: 'PropertyDefinition',
              computed: true,
              readonly: true,
              key: expect.objectContaining({
                type: 'MemberExpression',
                object: expect.objectContaining({name: 'Symbol'}),
                property: expect.objectContaining({name: 'toStringTag'}),
              }),
            }),
          ]),
        },
      });
    });

    test('computed keys on interfaces and object types (including value-bound keys and spread)', async () => {
      const source = `
        import {MY_SYM} from './sym';
        import {NS} from './ns';
        declare const LOCAL_SYM: unique symbol;
        export interface Foo<T> {
          [Symbol.iterator](): Iterator<T>;
          [Symbol.dispose](): void;
          readonly [Symbol.toStringTag]?: string;
          [MY_SYM](): string;
          [NS.KEY](): number;
          get [MY_SYM](): string;
          [LOCAL_SYM]: number;
          readonly [NS.KEY]?: string;
          ['litProp']: boolean;
          [1]: string;
          [-1]: number;
        }
        export type Bar<T> = {
          [Symbol.asyncIterator](): AsyncIterator<T>,
          readonly [Symbol.toStringTag]: string,
          ['lit'](): boolean,
          [1](): string,
          [-1](): number,
        };
        export type Spread<T> = {
          ...T,
          [Symbol.iterator](): Iterator<string>,
        };
      `;
      const result = await translate(source, prettierConfig);
      expect(result).toContain("import {MY_SYM} from './sym';");
      expect(result).toContain("import {NS} from './ns';");
      expect(result).toContain('[Symbol.iterator](): Iterator<T>;');
      expect(result).toContain('[Symbol.dispose](): void;');
      expect(result).toContain(
        'readonly [Symbol.toStringTag]?: string | undefined;',
      );
      expect(result).toContain('[MY_SYM](): string;');
      expect(result).toContain('[NS.KEY](): number;');
      expect(result).toContain('get [MY_SYM](): string;');
      expect(result).toContain('[LOCAL_SYM]: number;');
      expect(result).toContain('readonly [NS.KEY]?: string | undefined;');
      expect(result).toContain("['litProp']: boolean;");
      expect(result).toContain('[1]: string;');
      expect(result).toContain('[-1]: number;');
      expect(result).toContain('[Symbol.asyncIterator](): AsyncIterator<T>;');
      expect(result).toContain('readonly [Symbol.toStringTag]: string;');
      expect(result).toContain("['lit'](): boolean;");
      expect(result).toContain('[1](): string;');
      expect(result).toContain('[-1](): number;');
      expect(result).toContain('Omit<');
      expect(result).not.toContain('@@');
      expect(result).not.toContain('$$Key$$');

      expect(() =>
        parseTS(result, {loc: true, range: true, sourceType: 'module'}),
      ).not.toThrow();
    });
  });

  test('Flow source class with [Symbol.*] and value keys translates cleanly without retaining type-only Symbol shadow', async () => {
    const source = `
      import type {Symbol} from './ast';
      import {key1} from './keys';
      function helper(s: Symbol): void {}
      export class Impl<T> {
        [Symbol.iterator](): Iterator<T> {
          throw new Error();
        }
        [Symbol.dispose](): void {}
        readonly [Symbol.toStringTag]: string = 'Impl';
        [key1]: number = 1;
      }
    `;
    const result = await translateFlowToTSDef(source, prettierConfig);
    expect(result).not.toContain('./ast');
    expect(result).toContain("import {key1} from './keys';");
    expect(result).toContain('[Symbol.iterator](): Iterator<T>;');
    expect(result).toContain('[Symbol.dispose](): void;');
    expect(result).toContain('readonly [Symbol.toStringTag]: string;');
    expect(result).toContain('[key1]: number;');
    expect(result).not.toContain('@@');
    expect(() =>
      parseTS(result, {loc: true, range: true, sourceType: 'module'}),
    ).not.toThrow();
  });

  test('TSDefToFlowDef preserves computed [Symbol.*] keys, static, typeParameters, and round-trips through flow-parser', async () => {
    const source = `
      declare const key1: unique symbol;
      export declare class Foo<T> {
        static [Symbol.toStringTag]: string;
        static [Symbol.iterator]: () => Iterator<number>;
        static [Symbol.dispose]<U>(x: U): U;
        static get [Symbol.asyncIterator](): AsyncIterator<number>;
        [Symbol.iterator](): Iterator<T>;
        [key1]: number;
        ['foo']: string;
        [1_000](): void;
      }
      export interface Bar<T> {
        [Symbol.asyncIterator](): AsyncIterator<T>;
        [key1]: number;
        ['foo']: string;
        [MY_SYM](): number;
      }
    `;
    const result = await unstable_translateTSDefToFlowDef(
      source,
      prettierConfig,
    );
    expect(result).toContain('static [Symbol.toStringTag]: string;');
    expect(result).toContain(
      'static [Symbol.iterator]: () => Iterator<number>;',
    );
    expect(result).toContain('static [Symbol.dispose]<U>(x: U): U;');
    expect(result).toContain(
      'static get [Symbol.asyncIterator](): AsyncIterator<number>;',
    );
    expect(result).toContain('[Symbol.iterator](): Iterator<T>;');
    expect(result).toContain('[key1]: number;');
    expect(result).toContain("['foo']: string;");
    expect(result).toContain('[1_000](): void;');
    expect(result).not.toContain('@@');
    expect(() => parseFlow(result, {flow: 'all'})).not.toThrow();
  });

  test('TSDefToFlowDef rejects computed getters in object type literals', async () => {
    await expect(
      unstable_translateTSDefToFlowDef(
        `export type T = { get [Symbol.toStringTag](): string };`,
        prettierConfig,
      ),
    ).rejects.toThrow('computed accessor signature');
  });
});
