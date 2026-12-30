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
    const sourceCode = context.getSourceCode();

    function isMirroredStringEnum(node) {
      return (
        node.members.length &&
        node.members.every(
          member =>
            member.type === 'EnumStringMember' &&
            member.init != null &&
            member.id.name === member.init.value,
        )
      );
    }

    function report(node) {
      context.report({
        node,
        messageId: 'defaultIfPossible',
        fix(fixer) {
          return node.members
            .map(member => {
              const hasCommentsInInitializer = sourceCode
                .getCommentsInside(member)
                .some(
                  comment =>
                    comment.range[0] >= member.id.range[1] &&
                    comment.range[1] <= member.range[1],
                );
              if (hasCommentsInInitializer) {
                return null;
              }
              return fixer.removeRange([member.id.range[1], member.range[1]]);
            })
            .filter(fix => fix !== null);
        },
      });
    }

    return {
      // Older parsers emit one body node per enum kind.
      EnumStringBody(node) {
        if (isMirroredStringEnum(node)) {
          report(node);
        }
      },
      // Newer parsers emit a single `EnumBody` node with an
      // `explicitType` string (or null) and `hasUnknownMembers` boolean.
      EnumBody(node) {
        if (isMirroredStringEnum(node)) {
          report(node);
        }
      },
    };
  },
};
