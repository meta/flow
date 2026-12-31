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
        'Disallow object literals keyed by Flow Enum members cast to string',
    },
    messages: {
      message:
        'Use a function with a switch statement rather than an object literal to map Flow Enums to other values.',
    },
    schema: [],
  },
  create(context) {
    return {
      ObjectExpression(node) {
        const {properties} = node;
        if (
          !properties.length ||
          !properties.every(
            prop =>
              prop.type === 'Property' &&
              prop.computed &&
              isEnumStringCast(prop.key),
          )
        ) {
          return;
        }
        context.report({
          node,
          messageId: 'message',
        });
      },
    };
  },
};

function unwrapParens(node) {
  let current = node;
  while (current != null && current.type === 'ParenthesizedExpression') {
    current = current.expression;
  }
  return current;
}

function isEnumAccess(node) {
  const inner = unwrapParens(node);
  return (
    inner != null &&
    inner.type === 'MemberExpression' &&
    inner.property != null &&
    inner.property.type === 'Identifier' &&
    !inner.computed
  );
}

/**
 * Matches `String(Foo.A)` or `Foo.A as string`.
 */
function isEnumStringCast(node) {
  const inner = unwrapParens(node);
  if (inner == null) {
    return false;
  }
  if (inner.type === 'CallExpression') {
    const {callee, arguments: args} = inner;
    return (
      callee != null &&
      callee.type === 'Identifier' &&
      callee.name === 'String' &&
      args.length === 1 &&
      isEnumAccess(args[0])
    );
  }
  if (inner.type === 'AsExpression') {
    return (
      inner.typeAnnotation != null &&
      inner.typeAnnotation.type === 'StringTypeAnnotation' &&
      isEnumAccess(inner.expression)
    );
  }
  return false;
}
