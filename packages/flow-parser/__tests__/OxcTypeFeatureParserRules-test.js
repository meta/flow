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

import {parse} from '../__test_utils__/parse';

describe('oxcTypeFeatureParserRules', () => {
  const wave1Legacy = 'type Exact = {|a: string|};';
  const mappedTypeComma = 'type A = {[K in keyof O]: T,};';

  test('defaults to off and allows both wave1 and wave2 legacy forms', () => {
    expect(() => parse(wave1Legacy)).not.toThrow();
    expect(() => parse(mappedTypeComma)).not.toThrow();
    expect(() =>
      parse(wave1Legacy, {oxcTypeFeatureParserRules: 'off'}),
    ).not.toThrow();
    expect(() =>
      parse(mappedTypeComma, {oxcTypeFeatureParserRules: 'off'}),
    ).not.toThrow();
  });

  test('wave1 rejects wave1 rules while allowing trailing comma in mapped type', () => {
    expect(() =>
      parse(wave1Legacy, {oxcTypeFeatureParserRules: 'wave1'}),
    ).toThrow(/explicit exact object type/);
    expect(() =>
      parse(mappedTypeComma, {oxcTypeFeatureParserRules: 'wave1'}),
    ).not.toThrow();
  });

  test('wave2 rejects both wave1 rules and trailing comma in mapped type', () => {
    expect(() =>
      parse(wave1Legacy, {oxcTypeFeatureParserRules: 'wave2'}),
    ).toThrow(/explicit exact object type/);
    expect(() =>
      parse(mappedTypeComma, {oxcTypeFeatureParserRules: 'wave2'}),
    ).toThrow(/Unexpected `,` after a mapped type/);
  });

  test('does not emit oxc errors on non-Flow files under require-pragma', () => {
    const ast = parse('const x = (1: number);', {
      flow: 'require-pragma',
      oxcTypeFeatureParserRules: 'wave1',
      throwOnParseErrors: false,
    });
    expect(ast).toMatchObject({errors: expect.any(Array)});
    expect(ast).not.toMatchObject({
      errors: expect.arrayContaining([
        expect.objectContaining({
          message:
            'Unexpected `(expr: Type)` type cast. Write it as `expr as Type`.',
        }),
      ]),
    });
  });

  test('rejects invalid string values', () => {
    expect(() =>
      // $FlowExpectedError[incompatible-type] Testing runtime validation.
      parse('const x = 1;', {
        oxcTypeFeatureParserRules: 'wave3',
      }),
    ).toThrow(
      'oxcTypeFeatureParserRules option must be "off", "wave1", or "wave2" if set',
    );
  });
});
