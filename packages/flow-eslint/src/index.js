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

import type {Program} from 'flow-estree';
import type {VisitorKeysType} from 'flow-parser';
import type {PartialAnalyzeOptions, ScopeManager} from './scope-manager';

import * as HermesParser from 'flow-parser';
import {analyze} from './scope-manager';

type ParserModule = Readonly<{
  FlowVisitorKeys: VisitorKeysType,
  SimpleTraverser: typeof HermesParser.SimpleTraverser,
  parse: (
    code: string,
    options?: Readonly<{
      allowReturnOutsideFunction?: boolean,
      enableExperimentalComponentSyntax?: boolean,
      enableExperimentalFlowMatchSyntax?: boolean,
      enableExperimentalFlowRecordSyntax?: boolean,
      flow?: 'all' | 'detect' | 'require-pragma',
      sourceFilename?: string,
      sourceType?: 'module' | 'script',
      tokens?: boolean,
    }>,
  ) => Program,
}>;

type OxcParserMode = 'off' | 'oxc-based' | 'oxc-based-compat';

let oxcParserModule: ?ParserModule = null;
let oxcCompatParserModule: ?ParserModule = null;

function resolveOxcParserMode(options?: ParseForESLintOptions): OxcParserMode {
  const mode = options?.useOxcParser;
  if (mode == null || mode === 'off') {
    return 'off';
  }
  if (mode === 'oxc-based' || mode === 'oxc-based-compat') {
    return mode;
  }
  throw new Error(
    'useOxcParser option must be "off", "oxc-based", or "oxc-based-compat" if set',
  );
}

function getParser(mode: OxcParserMode): ParserModule {
  if (mode === 'oxc-based') {
    if (oxcParserModule == null) {
      // $FlowExpectedError[untyped-import] - `flow-parser/oxc-based` ships `.d.ts` typings
      oxcParserModule = require('flow-parser/oxc-based') as ParserModule;
    }
    return oxcParserModule;
  }
  if (mode === 'oxc-based-compat') {
    if (oxcCompatParserModule == null) {
      const mod = require('flow-parser/oxc-based-compat');
      oxcCompatParserModule = {
        FlowVisitorKeys: mod.FlowVisitorKeys,
        SimpleTraverser: mod.SimpleTraverser,
        parse: mod.parse,
      };
    }
    return oxcCompatParserModule;
  }
  return {
    FlowVisitorKeys: HermesParser.FlowVisitorKeys,
    SimpleTraverser: HermesParser.SimpleTraverser,
    parse: HermesParser.parse,
  };
}

type ParseForESLintOptions = Readonly<{
  ...PartialAnalyzeOptions,
  /**
   * ESLint passes `filePath` rather than `sourceFilename`; used as a fallback
   * for extension-based detection when `useOxcParser` is enabled.
   */
  filePath?: string,
  /**
   * Which files may use Flow syntax; see flow-parser's `flow` option.
   * Defaults to `'all'`.
   */
  flow?: 'all' | 'detect' | 'require-pragma',
  /**
   * Path of the file being parsed; lets the parser recognise ambient files
   * (`.d.ts`, `.js.flow`) by extension.
   */
  sourceFilename?: string,
  /**
   * Select the underlying parser backend:
   * - `'off'` (default): `flow-parser`
   * - `'oxc-based'`: `flow-parser/oxc-based` (Oxc/TS-ESTree+Flow AST)
   * - `'oxc-based-compat'`: `flow-parser/oxc-based-compat` (Oxc backend converted to Flow-ESTree AST)
   */
  useOxcParser?: OxcParserMode,
}>;

function parse(code: string, options?: ParseForESLintOptions): Program {
  const oxcMode = resolveOxcParserMode(options);
  const parser = getParser(oxcMode);
  const fallbackFilename =
    oxcMode !== 'off' &&
    options?.filePath != null &&
    options.filePath !== '<input>' &&
    options.filePath !== '<text>'
      ? options.filePath
      : undefined;
  const sourceFilename = options?.sourceFilename ?? fallbackFilename;
  const parserOptions = {
    allowReturnOutsideFunction: true,
    flow: options?.flow ?? ('all' as 'all'),
    sourceType: options?.sourceType ?? ('module' as 'module'),
    tokens: true,
    enableExperimentalComponentSyntax:
      options?.enableExperimentalComponentSyntax ?? true,
    enableExperimentalFlowMatchSyntax:
      options?.enableExperimentalFlowMatchSyntax ?? true,
    enableExperimentalFlowRecordSyntax:
      options?.enableExperimentalFlowRecordSyntax ?? true,
    ...(sourceFilename != null ? {sourceFilename} : null),
  };

  try {
    const ast = parser.parse(code, parserOptions);
    return ast;
  } catch (e) {
    // Format error location for ESLint
    if (e instanceof SyntaxError) {
      // $FlowFixMe[prop-missing]
      const loc: ?Readonly<{column: number, line: number}> = e.loc;
      if (loc != null) {
        // $FlowFixMe[prop-missing]
        e.lineNumber = loc.line;
        // $FlowFixMe[prop-missing]
        e.column = loc.column;
      }
    }

    throw e;
  }
}

const VisitorKeys = HermesParser.FlowVisitorKeys;

const meta: Readonly<{name: string, version: string}> = {
  name: 'flow-eslint',
  // $FlowExpectedError[untyped-import]
  version: require('../package.json').version as string,
};

type ParseForESLintReturn = {
  ast: Program,
  scopeManager: ScopeManager,
  visitorKeys: VisitorKeysType,
};
function parseForESLint(
  code: string,
  options?: ParseForESLintOptions,
): ParseForESLintReturn {
  const oxcMode = resolveOxcParserMode(options);
  const parser = getParser(oxcMode);
  const ast = parse(code, options);

  // set the parent pointers
  parser.SimpleTraverser.traverse(ast, {
    enter(node, parent) {
      // $FlowExpectedError[cannot-write]
      node.parent = parent;
    },
    leave() {},
  });

  const {
    filePath: _filePath,
    flow: _flow,
    sourceFilename: _sourceFilename,
    useOxcParser: _useOxcParser,
    ...analyzeOptions
  } = options ?? {};
  const scopeManager = analyze(ast, {
    ...analyzeOptions,
    childVisitorKeys: parser.FlowVisitorKeys,
  });

  return {
    ast,
    scopeManager,
    visitorKeys: parser.FlowVisitorKeys,
  };
}

export type * from './scope-manager';
export type {OxcParserMode, ParseForESLintOptions, ParseForESLintReturn};
export {ScopeType, DefinitionType} from './scope-manager';
export {parse, parseForESLint, VisitorKeys, meta};
