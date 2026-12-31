/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @format
 * @oncall flow
 */

'use strict';

const TS_FILE_RE = /\.(?:[cm]?tsx?|d\.ts)$/i;

module.exports = {
  meta: {
    type: 'suggestion',
    docs: {
      description:
        'Prefer defaulted Flow string enum members when every member value mirrors its member name',
    },
    messages: {
      defaultIfPossible:
        'All your member values are strings which mirror their member name. This is the default behavior if you omit a member value, so you should omit it.',
    },
    fixable: 'code',
    schema: [],
  },
  create(context) {
    const filename = context.filename ?? context.getFilename();
    if (TS_FILE_RE.test(filename)) {
      return {};
    }

    const sourceCode = context.sourceCode ?? context.getSourceCode();

    function checkFlowEnumBody(node) {
      if (node.parent != null && node.parent.const === true) {
        return;
      }
      if (
        Array.isArray(node.members) &&
        node.members.length > 0 &&
        node.members.every(
          member =>
            member.type === 'EnumStringMember' &&
            member.id != null &&
            member.init != null &&
            typeof member.init.value === 'string' &&
            member.id.name === member.init.value,
        )
      ) {
        context.report({
          node,
          messageId: 'defaultIfPossible',
          fix(fixer) {
            const fixes = [];
            for (const member of node.members) {
              const endOffset = Array.isArray(member.init.range)
                ? member.init.range[1]
                : member.range[1];
              const hasCommentsInInitializer = sourceCode
                .getCommentsInside(member)
                .some(
                  comment =>
                    comment.range[0] >= member.id.range[1] &&
                    comment.range[1] <= endOffset,
                );
              if (hasCommentsInInitializer) {
                // Flow enums cannot mix defaulted and initialized members, so
                // bail out of the whole autofix if any member has a comment.
                return null;
              }
              fixes.push(fixer.removeRange([member.id.range[1], endOffset]));
            }
            return fixes;
          },
        });
      }
    }

    return {
      // Older parsers emit one body node per enum kind.
      EnumStringBody: checkFlowEnumBody,
      // Newer Flow ESTree parsers emit a single `EnumBody` node.
      EnumBody: checkFlowEnumBody,
    };
  },
};
