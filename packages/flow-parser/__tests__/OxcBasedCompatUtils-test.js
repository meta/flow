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
});
