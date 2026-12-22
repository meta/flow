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

let oxcParserModule: ?ParserModule = null;

function getParser(options?: ParseForESLintOptions): ParserModule {
  if (options?.useOxcParser === true) {
    if (oxcParserModule == null) {
      // $FlowExpectedError[untyped-import] - `flow-parser/oxc-based` ships `.d.ts` typings
      oxcParserModule = require('flow-parser/oxc-based') as ParserModule;
    }
    return oxcParserModule;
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
   * Opt in to `flow-parser/oxc-based` instead of `flow-parser`.
   * Defaults to `false`.
   */
  useOxcParser?: boolean,
}>;

function parse(code: string, options?: ParseForESLintOptions): Program {
  const parser = getParser(options);
  const fallbackFilename =
    options?.useOxcParser === true &&
    options.filePath != null &&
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
  const parser = getParser(options);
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
export type {ParseForESLintOptions, ParseForESLintReturn};
export {ScopeType, DefinitionType} from './scope-manager';
export {parse, parseForESLint, VisitorKeys, meta};
