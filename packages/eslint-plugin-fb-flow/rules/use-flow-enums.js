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

function isIdentifier(node, expectedName) {
  return (
    node != null &&
    node.type === 'Identifier' &&
    (expectedName === undefined || node.name === expectedName)
  );
}

function isLegacyEnum(node) {
  const {callee, arguments: args} = node;
  const literalTypes = new Set(['TemplateLiteral', 'Literal']);
  const uniqueValues = new Set();
  const uniqueKeys = new Set();
  const uniqueTypes = new Set();
  if (
    (isIdentifier(callee, 'keyMirror') ||
      (callee.type === 'MemberExpression' &&
        !callee.computed &&
        isIdentifier(callee.object, 'Object') &&
        isIdentifier(callee.property, 'freeze'))) &&
    args.length === 1 &&
    args[0].type === 'ObjectExpression' &&
    args[0].properties.length > 0 &&
    args[0].properties.every(prop => {
      const isLiteral =
        prop.type === 'Property' &&
        !prop.computed &&
        !prop.shorthand &&
        !prop.method &&
        prop.key != null &&
        prop.value != null &&
        isIdentifier(prop.key) &&
        /^[A-Z]/.test(prop.key.name) &&
        literalTypes.has(prop.value.type) &&
        (prop.value.type !== 'Literal' ||
          /^[-a-zA-Z_0-9]*$/.test(String(prop.value.value)));

      if (prop.value != null && prop.value.value != null) {
        uniqueValues.add(prop.value.value);
      } else if (prop.key != null) {
        uniqueValues.add(prop.key.name);
      }

      if (prop.key != null) {
        uniqueKeys.add(prop.key.name);
      }

      if (prop.value != null) {
        uniqueTypes.add(typeof prop.value.value);
      }

      return isLiteral;
    }) &&
    uniqueKeys.size === args[0].properties.length &&
    uniqueValues.size === args[0].properties.length &&
    uniqueTypes.size === 1
  ) {
    return true;
  }
  return false;
}

module.exports = {
  meta: {
    messages: {
      useFlowEnumsObjectFreeze:
        'Use Flow Enums when creating enum objects. Ex. `enum Foo { {{key}} = {{value}}, ... }`',
      useFlowEnumsKeyMirror:
        'Use Flow Enums when creating enum objects. Ex. `enum Foo { {{key}}, ... }`',
    },
    schema: [],
  },
  create(context) {
    return {
      CallExpression(node) {
        if (isLegacyEnum(node)) {
          const key = node.arguments[0].properties[0].key.name;
          const value = node.arguments[0].properties[0].value.value;
          if (value) {
            context.report({
              node,
              messageId: 'useFlowEnumsObjectFreeze',
              data: {
                key,
                value: String(value),
              },
            });
          } else {
            context.report({
              node,
              messageId: 'useFlowEnumsKeyMirror',
              data: {
                key,
              },
            });
          }
        }
      },
    };
  },
};
