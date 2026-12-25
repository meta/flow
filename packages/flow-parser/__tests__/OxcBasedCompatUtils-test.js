/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 * @format
 */

'use strict';

import {
  decodeTemplateCookedLenient,
  isAmbientFilename,
  isTypeScriptFilename,
  skipBackwardWsAndComments,
  skipClosingParensWsComments,
  skipWsAndComments,
  startsWithWord,
  subspanLoc,
  trimTrailingMemberSeparator,
} from '../oxidized-src/oxc-based-compat/converterUtils';
import {decodeJsxEntities} from '../oxidized-src/oxc-based-compat/decodeJsxEntities';

describe('oxc-based-compat utilities', () => {
  test('decodeJsxEntities decodes named, decimal, and hex entities without Object.prototype leaks', () => {
    expect(decodeJsxEntities('plain text')).toBe('plain text');
    expect(
      decodeJsxEntities('a &amp; b &lt; c &gt; &quot;d&quot; &nbsp;'),
    ).toBe('a & b < c > "d" \u00a0');
    expect(decodeJsxEntities('&#65;&#x42;&#x1F600;')).toBe('AB\u{1F600}');
    expect(decodeJsxEntities('&#x110000;&#xD800;')).toBe('\ufffd\ufffd');
    expect(decodeJsxEntities('&toString;&__proto__;&notAnEntity;')).toBe(
      '&toString;&__proto__;&notAnEntity;',
    );
  });

  test('decodeTemplateCookedLenient handles octal, invalid hex/unicode, and line endings', () => {
    expect(decodeTemplateCookedLenient('a\\nb\\20c')).toBe('a\nb\u0010c');
    expect(decodeTemplateCookedLenient('\\u{999999}\\xZZ')).toBe('\ufffdxZZ');
    expect(decodeTemplateCookedLenient('\\x41\\u0042\\u{43}')).toBe('ABC');
    expect(decodeTemplateCookedLenient('a\\\r\nb\r\nc\rd')).toBe('ab\nc\nd');
  });

  test('filename classifiers distinguish TypeScript and ambient .d.ts files', () => {
    expect(isTypeScriptFilename('a.ts')).toBe(true);
    expect(isTypeScriptFilename('a.tsx')).toBe(true);
    expect(isTypeScriptFilename('a.mts')).toBe(true);
    expect(isTypeScriptFilename('a.d.ts')).toBe(true);
    expect(isTypeScriptFilename('a.js')).toBe(false);
    expect(isTypeScriptFilename('a.js.flow')).toBe(false);

    expect(isAmbientFilename('a.d.ts')).toBe(true);
    expect(isAmbientFilename('a.d.mts')).toBe(true);
    expect(isAmbientFilename('a.d.cts')).toBe(true);
    expect(isAmbientFilename('a.js.flow')).toBe(false);
    expect(isAmbientFilename('a.ts')).toBe(false);
    expect(isAmbientFilename(null)).toBe(false);
  });

  test('word and comment scanning helpers handle forward, backward, and paren skips', () => {
    expect(startsWithWord('readonly a', 0, 'readonly')).toBe(true);
    expect(startsWithWord('readonlyProp', 0, 'readonly')).toBe(false);

    const text = '  /* block */ // line\n  foo';
    expect(skipWsAndComments(text, 0, text.length)).toBe(text.indexOf('foo'));

    const back = 'foo /* c */  ';
    expect(skipBackwardWsAndComments(back, back.length, 0)).toBe(3);

    const nestedOpen = 'foo /* see src/*.js */ ';
    expect(skipBackwardWsAndComments(nestedOpen, nestedOpen.length, 0)).toBe(3);

    const lineComment = 'a: number // note\n  ';
    expect(skipBackwardWsAndComments(lineComment, lineComment.length, 0)).toBe(
      9,
    );

    const strWithSlashStar = '"a/*b": number /* c */ ';
    expect(
      skipBackwardWsAndComments(strWithSlashStar, strWithSlashStar.length, 0),
    ).toBe(14);

    const parens = ' ) /* c */ ),';
    expect(skipClosingParensWsComments(parens, 0, parens.length)).toBe(
      parens.indexOf(','),
    );
  });

  test('subspanLoc and trimTrailingMemberSeparator compute accurate spans across lines and comments', () => {
    const src = 'a: number /* c */ ,\n';
    const anchor = {
      start: 0,
      end: 19,
      range: [0, 19] as [number, number],
      loc: {
        source: 't.js',
        start: {line: 1, column: 0},
        end: {line: 1, column: 19},
      },
    };
    const trimmed = trimTrailingMemberSeparator(src, anchor);
    expect(trimmed.range).toEqual([0, 9]);
    expect(trimmed.loc.end).toEqual({line: 1, column: 9});

    const multi = 'line1\n  readonly x';
    const multiAnchor = {
      start: 0,
      end: multi.length,
      range: [0, multi.length] as [number, number],
      loc: {
        source: 't.js',
        start: {line: 3, column: 0},
        end: {line: 4, column: 12},
      },
    };
    const roLoc = subspanLoc(multi, multiAnchor, 8, 16);
    expect(roLoc).toEqual({
      source: 't.js',
      start: {line: 4, column: 2},
      end: {line: 4, column: 10},
    });
  });
});
