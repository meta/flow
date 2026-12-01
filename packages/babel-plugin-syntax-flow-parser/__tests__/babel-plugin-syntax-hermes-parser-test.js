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

// $FlowExpectedError[untyped-import]
import {transformSync} from '@babel/core';
// $FlowExpectedError[untyped-import]
import stripFlowTypes from '@babel/plugin-transform-flow-strip-types';

// $FlowExpectedError[untyped-import] The re-export shim is intentionally untyped.
import hermesParserPlugin from '..';
import * as HermesParser from 'flow-parser';

const MODULE_PREAMBLE = '// @flow\n\n"use strict";\n\n';
const NON_FLOW_MODULE_PREAMBLE = '"use strict";\n\n';

describe('babel-plugin-syntax-hermes-parser', () => {
  const parseSpy = jest.spyOn(HermesParser, 'parse');

  afterEach(() => {
    parseSpy.mockClear();
  });

  test('should parse Flow files', () => {
    const code = MODULE_PREAMBLE + 'const a: number = 1;';
    const output = transformSync(code, {
      plugins: [hermesParserPlugin],
    });
    expect(output.code).toMatchInlineSnapshot(`
      ""use strict";

      const a = 1;"
    `);
    expect(parseSpy).toHaveBeenCalledTimes(1);
  });

  test('preserves translator comments on the intended calls with retainLines', () => {
    const code = [
      '// TRANSLATORS: noun',
      'const noun: string = gettext("Open"); // trailing',
      '// TRANSLATORS: verb',
      '// Translate as a command, not as a status.',
      'const verb = <span>{gettext(/* button label */ "Open")}</span>;',
    ].join('\n');
    const output = transformSync(code, {
      babelrc: false,
      configFile: false,
      plugins: [hermesParserPlugin, stripFlowTypes],
      retainLines: true,
    });
    expect(output.code).toMatchInlineSnapshot(`
      "// TRANSLATORS: noun
      const noun = gettext(\"Open\"); // trailing
      // TRANSLATORS: verb
      // Translate as a command, not as a status.
      const verb = <span>{gettext(/* button label */\"Open\")}</span>;"
    `);
  });

  test('preserves comments inside empty argument lists and JSX containers', () => {
    const code = 'const label = <>{/* JSX */}{gettext(/* arguments */)}</>;';
    const options = {
      babelrc: false,
      configFile: false,
      plugins: [hermesParserPlugin],
    };
    expect(transformSync(code, options).code).toBe(code);
    expect(
      transformSync(code, {...options, parserOpts: {attachComment: false}})
        .code,
    ).toBe('const label = <>{}{gettext()}</>;');
    expect(transformSync(code, {...options, comments: false}).code).toBe(
      'const label = <>{}{gettext()}</>;',
    );
  });

  test('keeps trailing comments inside a parenthesized JSX expression', () => {
    const output = transformSync(
      'const label = <X>{(value /* A */) /* B */}</X>;',
      {
        babelrc: false,
        configFile: false,
        plugins: [hermesParserPlugin],
      },
    );
    expect(output.code).toBe('const label = <X>{value /* A */ /* B */}</X>;');
  });

  test('keeps purity annotations before parenthesized calls', () => {
    const output = transformSync('const value = /*#__PURE__*/ (makeValue());', {
      babelrc: false,
      configFile: false,
      plugins: [hermesParserPlugin],
    });
    expect(output.code).toBe('const value = /*#__PURE__*/makeValue();');
  });

  test('should parse files without @flow annotation', () => {
    const code = NON_FLOW_MODULE_PREAMBLE + 'const a: number = 1;';
    const output = transformSync(code, {
      plugins: [hermesParserPlugin],
    });
    expect(output.code).toMatchInlineSnapshot(`
      ""use strict";

      const a = 1;"
    `);
    expect(parseSpy).toHaveBeenCalledTimes(1);
  });

  test('should skip TypeScript files', () => {
    const code = NON_FLOW_MODULE_PREAMBLE + 'const a: number = 1;';
    const output = transformSync(code, {
      plugins: [hermesParserPlugin],
      filename: 'foo.ts',
    });
    expect(output.code).toMatchInlineSnapshot(`
      ""use strict";

      const a = 1;"
    `);
    expect(parseSpy).toHaveBeenCalledTimes(0);
  });

  test('should parse component syntax when enabled', () => {
    const code = MODULE_PREAMBLE + 'component Foo() {}';
    const output = transformSync(code, {
      plugins: [hermesParserPlugin],
      parserOpts: {
        enableExperimentalComponentSyntax: true,
      },
    });
    expect(output.code).toMatchInlineSnapshot(`
      ""use strict";

      function Foo() {}"
    `);
    expect(parseSpy).toHaveBeenCalledTimes(1);
  });

  describe("with parseLangTypes = 'flow'", () => {
    test('should parse Flow files', () => {
      const code = MODULE_PREAMBLE + 'const a: number = 1;';
      const output = transformSync(code, {
        plugins: [hermesParserPlugin],
      });
      expect(output.code).toMatchInlineSnapshot(`
      ""use strict";

      const a = 1;"
    `);
      expect(parseSpy).toHaveBeenCalledTimes(1);
    });

    test('should skip files without @flow annotation ', () => {
      const code = NON_FLOW_MODULE_PREAMBLE + 'class Foo {}';
      const output = transformSync(code, {
        plugins: [[hermesParserPlugin, {parseLangTypes: 'flow'}]],
      });
      expect(output.code).toBe(code);
      expect(parseSpy).toHaveBeenCalledTimes(0);
    });
  });
});
