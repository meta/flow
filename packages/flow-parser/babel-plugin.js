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

// This file ships as-is (it is not run through the `dist` build), so it must be
// runtime-valid CommonJS. Flow types are written in comment syntax accordingly.

/*:: import type {BabelComment, ParserOptions} from 'flow-parser'; */

const FlowParser = require('flow-parser');

/*::
type BabelParserOptions = {...ParserOptions, attachComment?: boolean};
type CommentPlacement = 'leading' | 'trailing' | 'inner';
type VisitorKeys = {readonly [key: string]: ?ReadonlyArray<string>};
type ASTObject = {readonly [key: string]: unknown};
type LocatedNode = {
  readonly node: ASTObject,
  readonly type: string,
  readonly start: number,
  readonly end: number,
};

type Options = {
  // When set to 'flow', will check files for a `@flow` annotation to apply
  // this plugin, otherwise falling back to Babel's parser.
  //
  // This is independent of `parserOpts.flow`, which may customise 'detect'
  // behaviour within flow-parser (downstream from this plugin).
  //
  // Defaults to 'all'.
  parseLangTypes?: 'flow' | 'all',
};
*/

function locatedNode(value /*: unknown */) /*: ?LocatedNode */ {
  if (value == null || typeof value !== 'object') {
    return null;
  }
  const {type, start, end} = value;
  if (
    typeof type !== 'string' ||
    typeof start !== 'number' ||
    typeof end !== 'number' ||
    start >= end
  ) {
    return null;
  }
  return {node: value, type, start, end};
}

function attachComments(
  program /*: LocatedNode */,
  comments /*: ReadonlyArray<BabelComment> */,
  code /*: string */,
  visitorKeys /*: VisitorKeys */,
  addComments /*: (node: ASTObject, placement: CommentPlacement, comments: Array<BabelComment>) => void */,
) {
  const leading /*: Array<[ASTObject, BabelComment]> */ = [];
  let index = 0;
  function visit(node /*: LocatedNode */, end /*: number */) {
    const children /*: Array<LocatedNode> */ = [];
    for (const key of visitorKeys[node.type] ?? []) {
      const value = node.node[key];
      for (const child of Array.isArray(value) ? value : [value]) {
        const located = locatedNode(child);
        if (located != null) {
          children.push(located);
        }
      }
    }
    // Babel visitor keys are not necessarily in source order.
    children.sort((a, b) => a.start - b.start || b.end - a.end);

    let i = 0;
    let previous /*: ?LocatedNode */ = null;
    while (index < comments.length && comments[index].end <= end) {
      const comment = comments[index];
      while (i < children.length && children[i].end <= comment.start) {
        const child = children[i++];
        if (previous == null || child.end > previous.end) {
          previous = child;
        }
      }
      const next = children[i];
      if (
        next != null &&
        next.start <= comment.start &&
        comment.end <= next.end
      ) {
        visit(next, Math.min(end, next.end));
        continue;
      }

      // Consecutive comments share the same gap between syntax nodes.
      const limit = next == null ? end : next.start;
      let groupEnd = index + 1;
      while (
        groupEnd < comments.length &&
        comments[groupEnd].end <= limit &&
        code
          .slice(comments[groupEnd - 1].end, comments[groupEnd].start)
          .trim() === ''
      ) {
        groupEnd++;
      }
      // Parentheses can be outside the range of the expression they wrap.
      const afterPrevious =
        previous == null
          ? null
          : code.slice(
              Math.max(previous.end, comments[index - 1]?.end ?? 0),
              comment.start,
            );
      const beforeNext =
        next != null &&
        next.start >= comments[groupEnd - 1].end &&
        /^[\s(]*$/.test(code.slice(comments[groupEnd - 1].end, next.start));
      for (; index < groupEnd; index++) {
        const current = comments[index];
        if (
          previous != null &&
          afterPrevious != null &&
          /^[^\S\r\n\u2028\u2029]*$/.test(afterPrevious) &&
          current.loc.start.line === comment.loc.start.line
        ) {
          addComments(previous.node, 'trailing', [current]);
        } else if (next != null && beforeNext) {
          leading.push([next.node, current]);
        } else if (
          previous != null &&
          afterPrevious != null &&
          /^[\s)]*,?\s*$/.test(afterPrevious)
        ) {
          addComments(previous.node, 'trailing', [current]);
        } else {
          addComments(node.node, 'inner', [current]);
        }
      }
    }
  }

  visit(program, code.length);
  // Babel prepends newly added leading comments.
  for (let i = leading.length - 1; i >= 0; i--) {
    const [node, comment] = leading[i];
    addComments(node, 'leading', [comment]);
  }
}

module.exports = function BabelPluginSyntaxFlowParser(
  // $FlowExpectedError[unclear-type] We don't have types for this.
  api /*: any */,
  options /*: Options */,
) /*: Readonly<{...}> */ {
  api.assertVersion('^7.0.0 || ^8.0.0-alpha.6');

  const {parseLangTypes = 'all'} = options;

  let curParserOpts /*: BabelParserOptions */ = {};
  let curFilename /*: ?string */ = null;

  return {
    name: 'syntax-flow-parser',

    manipulateOptions(
      opts /*: Readonly<{parserOpts: BabelParserOptions, filename?: ?string}> */,
    ) {
      curParserOpts = opts.parserOpts;
      curFilename = opts.filename;
    },

    // API suggested via https://babeljs.io/docs/babel-parser#will-the-babel-parser-support-a-plugin-system
    parserOverride(code /*: string */) {
      const filename = curFilename;
      if (
        filename != null &&
        (filename.endsWith('.ts') || filename.endsWith('.tsx'))
      ) {
        return;
      }

      const {attachComment, ...babelParserOpts} = curParserOpts;
      const parserOpts /*: ParserOptions */ = {};
      for (const [key, value] of Object.entries(babelParserOpts)) {
        if (FlowParser.ParserOptionsKeys.has(key)) {
          // $FlowExpectedError[incompatible-type]
          parserOpts[key] = value;
        }
      }

      if (parseLangTypes === 'flow' && !/@flow/.test(code)) {
        return;
      }

      if (parseLangTypes === 'all' && parserOpts.flow == null) {
        parserOpts.flow = 'all';
      }

      const ast = FlowParser.parse(code, {
        ...parserOpts,
        babel: true,
      });
      if (attachComment !== false && ast.comments.length > 0) {
        const program = locatedNode(ast.program);
        if (program != null) {
          attachComments(
            program,
            ast.comments,
            code,
            api.types.VISITOR_KEYS,
            api.types.addComments,
          );
        }
      }
      return ast;
    },

    pre() {
      curParserOpts = {};
    },
  };
};
