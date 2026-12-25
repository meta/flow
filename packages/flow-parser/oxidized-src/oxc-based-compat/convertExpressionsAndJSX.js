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

import type {OxcLiteral, OxcNode, OxcSpan} from './OxcAST';
import type {ConverterContext, RawNode} from './converterUtils';

import {
  attachTypeAndOptional,
  isConstTypeReference,
  locOf,
  rangeOf,
  skipClosingParensWsComments,
} from './converterUtils';
import {decodeJsxEntities} from './decodeJsxEntities';

export function convertLiteral(node: OxcLiteral, decodeJsx: boolean): RawNode {
  const loc = locOf(node);
  const range = rangeOf(node);
  const regex = node.regex;
  if (regex != null) {
    const pattern = regex.pattern;
    const flags = regex.flags;
    const raw = node.raw ?? `/${pattern}/${flags}`;
    let value: RegExp | null = node.value instanceof RegExp ? node.value : null;
    if (value == null) {
      try {
        value = new RegExp(pattern, flags);
      } catch {
        value = null;
      }
    }
    return {
      type: 'Literal',
      loc,
      value,
      raw,
      literalType: 'regexp',
      regex: {pattern, flags},
      range,
    };
  }

  if (typeof node.bigint === 'string') {
    const bigint = node.bigint;
    const raw = node.raw ?? `${bigint}n`;
    let value: bigint | null =
      typeof node.value === 'bigint' ? node.value : null;
    if (value == null && typeof BigInt === 'function') {
      try {
        value = BigInt(bigint);
      } catch {
        value = null;
      }
    }
    return {
      type: 'Literal',
      loc,
      value,
      raw,
      literalType: 'bigint',
      bigint,
      range,
    };
  }

  const val = node.value;
  if (val == null) {
    return {
      type: 'Literal',
      loc,
      value: null,
      raw: node.raw ?? 'null',
      literalType: 'null',
      range,
    };
  }

  if (typeof val === 'boolean') {
    return {
      type: 'Literal',
      loc,
      value: val,
      raw: node.raw ?? (val ? 'true' : 'false'),
      literalType: 'boolean',
      range,
    };
  }

  if (typeof val === 'number') {
    return {
      type: 'Literal',
      loc,
      value: val,
      raw: node.raw ?? String(val),
      literalType: 'numeric',
      range,
    };
  }

  const strVal = typeof val === 'string' ? val : String(val);
  return {
    type: 'Literal',
    loc,
    value: decodeJsx ? decodeJsxEntities(strVal) : strVal,
    raw: node.raw ?? JSON.stringify(strVal),
    literalType: 'string',
    range,
  };
}

function hasArrayTrailingComma(
  sourceText: string,
  node: OxcSpan,
  elements: ReadonlyArray<OxcNode | null>,
): boolean {
  if (elements.length === 0) {
    return false;
  }
  const last = elements[elements.length - 1];
  if (last == null) {
    return false;
  }
  const afterLast = skipClosingParensWsComments(sourceText, last.end, node.end);
  return afterLast < node.end && sourceText.charCodeAt(afterLast) === 44;
}

export function convertExpressionPatternOrJSX(
  ctx: ConverterContext,
  node: OxcNode,
): RawNode | null {
  switch (node.type) {
    // ---------- Expressions ----------
    case 'ArrayExpression':
      return {
        type: 'ArrayExpression',
        loc: locOf(node),
        elements: node.elements.map(el =>
          el != null ? ctx.convertNode(el) : null,
        ),
        trailingComma: hasArrayTrailingComma(
          ctx.sourceText,
          node,
          node.elements,
        ),
        range: rangeOf(node),
      };

    case 'ObjectExpression':
      return {
        type: 'ObjectExpression',
        loc: locOf(node),
        properties: node.properties.map(p => ctx.convertNode(p)),
        range: rangeOf(node),
      };

    case 'Property':
      return {
        type: 'Property',
        loc: locOf(node),
        key: ctx.convertNode(node.key),
        value: ctx.convertNode(node.value),
        kind: node.kind,
        method: node.method === true,
        shorthand: node.shorthand === true,
        computed: node.computed === true,
        range: rangeOf(node),
      };

    case 'SpreadElement':
      return {
        type: 'SpreadElement',
        loc: locOf(node),
        argument: ctx.convertNode(node.argument),
        range: rangeOf(node),
      };

    case 'SequenceExpression':
      return {
        type: 'SequenceExpression',
        loc: locOf(node),
        expressions: node.expressions.map(e => ctx.convertNode(e)),
        range: rangeOf(node),
      };

    case 'UnaryExpression':
      return {
        type: 'UnaryExpression',
        loc: locOf(node),
        operator: node.operator,
        argument: ctx.convertNode(node.argument),
        prefix: node.prefix,
        range: rangeOf(node),
      };

    case 'BinaryExpression':
      return {
        type: 'BinaryExpression',
        loc: locOf(node),
        left: ctx.convertNode(node.left),
        right: ctx.convertNode(node.right),
        operator: node.operator,
        range: rangeOf(node),
      };

    case 'LogicalExpression':
      return {
        type: 'LogicalExpression',
        loc: locOf(node),
        left: ctx.convertNode(node.left),
        right: ctx.convertNode(node.right),
        operator: node.operator,
        range: rangeOf(node),
      };

    case 'ConditionalExpression':
      return {
        type: 'ConditionalExpression',
        loc: locOf(node),
        test: ctx.convertNode(node.test),
        alternate: ctx.convertNode(node.alternate),
        consequent: ctx.convertNode(node.consequent),
        range: rangeOf(node),
      };

    case 'UpdateExpression':
      return {
        type: 'UpdateExpression',
        loc: locOf(node),
        operator: node.operator,
        argument: ctx.convertNode(node.argument),
        prefix: node.prefix === true,
        range: rangeOf(node),
      };

    case 'AssignmentExpression':
      return {
        type: 'AssignmentExpression',
        loc: locOf(node),
        operator: node.operator,
        left: ctx.convertNode(node.left),
        right: ctx.convertNode(node.right),
        range: rangeOf(node),
      };

    case 'MemberExpression':
      return {
        type: 'MemberExpression',
        loc: locOf(node),
        object: ctx.convertNode(node.object),
        property: ctx.convertNode(node.property),
        computed: node.computed === true,
        optional: node.optional === true,
        range: rangeOf(node),
      };

    case 'CallExpression':
      return {
        type: 'CallExpression',
        loc: locOf(node),
        callee: ctx.convertNode(node.callee),
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        arguments: node.arguments.map(a => ctx.convertNode(a)),
        optional: node.optional === true,
        range: rangeOf(node),
      };

    case 'NewExpression':
      return {
        type: 'NewExpression',
        loc: locOf(node),
        callee: ctx.convertNode(node.callee),
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        arguments: node.arguments.map(a => ctx.convertNode(a)),
        range: rangeOf(node),
      };

    case 'ChainExpression':
      return {
        type: 'ChainExpression',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        range: rangeOf(node),
      };

    case 'YieldExpression':
      return {
        type: 'YieldExpression',
        loc: locOf(node),
        argument: node.argument != null ? ctx.convertNode(node.argument) : null,
        delegate: node.delegate === true,
        range: rangeOf(node),
      };

    case 'AwaitExpression':
      return {
        type: 'AwaitExpression',
        loc: locOf(node),
        argument: ctx.convertNode(node.argument),
        range: rangeOf(node),
      };

    case 'MetaProperty':
      return {
        type: 'MetaProperty',
        loc: locOf(node),
        meta: ctx.convertIdentifier(node.meta),
        property: ctx.convertIdentifier(node.property),
        range: rangeOf(node),
      };

    case 'TaggedTemplateExpression':
      return {
        type: 'TaggedTemplateExpression',
        loc: locOf(node),
        tag: ctx.convertNode(node.tag),
        quasi: ctx.convertNode(node.quasi),
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        range: rangeOf(node),
      };

    case 'TemplateLiteral':
      return {
        type: 'TemplateLiteral',
        loc: locOf(node),
        quasis: node.quasis.map(q => ctx.convertNode(q)),
        expressions: node.expressions.map(e => ctx.convertNode(e)),
        range: rangeOf(node),
      };

    case 'ParenthesizedExpression':
      return ctx.convertNode(node.expression);

    case 'FlowTypeCastExpression':
      return {
        type: 'TypeCastExpression',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        typeAnnotation: ctx.convertTypeAnnotation(node.typeAnnotation),
        range: rangeOf(node),
      };

    case 'TSAsExpression':
    case 'TSTypeAssertion':
      if (isConstTypeReference(node.typeAnnotation)) {
        return {
          type: 'AsConstExpression',
          loc: locOf(node),
          expression: ctx.convertNode(node.expression),
          range: rangeOf(node),
        };
      }
      return {
        type: 'AsExpression',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        typeAnnotation: ctx.convertTypeNode(node.typeAnnotation),
        range: rangeOf(node),
      };

    case 'TSSatisfiesExpression':
      return {
        type: 'SatisfiesExpression',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        typeAnnotation: ctx.convertTypeNode(node.typeAnnotation),
        range: rangeOf(node),
      };

    case 'TSNonNullExpression':
      return {
        type: 'NonNullExpression',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        range: rangeOf(node),
      };

    case 'TSInstantiationExpression':
      return ctx.convertNode(node.expression);

    case 'FlowRecordExpression':
      return {
        type: 'RecordExpression',
        loc: locOf(node),
        recordConstructor: ctx.convertNode(node.constructor),
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        properties: {
          type: 'RecordExpressionProperties',
          loc: locOf(node.properties),
          properties: node.properties.properties.map(p => ctx.convertNode(p)),
          range: rangeOf(node.properties),
        },
        range: rangeOf(node),
      };

    // ---------- Match ----------
    case 'FlowMatchExpression':
      return {
        type: 'MatchExpression',
        loc: locOf(node),
        argument: ctx.convertNode(node.argument),
        cases: node.cases.map(c =>
          ctx.convertMatchCase(c, 'MatchExpressionCase'),
        ),
        range: rangeOf(node),
      };

    case 'FlowMatchStatement':
      return {
        type: 'MatchStatement',
        loc: locOf(node),
        argument: ctx.convertNode(node.argument),
        cases: node.cases.map(c =>
          ctx.convertMatchCase(c, 'MatchStatementCase'),
        ),
        range: rangeOf(node),
      };

    // ---------- Patterns ----------
    case 'ObjectPattern': {
      const out: RawNode = {
        type: 'ObjectPattern',
        loc: locOf(node),
        properties: node.properties.map(p => ctx.convertNode(p)),
        typeAnnotation:
          node.typeAnnotation != null
            ? ctx.convertTypeAnnotation(node.typeAnnotation)
            : null,
        range: rangeOf(node),
      };
      if (node.optional === true) {
        out.optional = true;
      }
      return out;
    }

    case 'ArrayPattern': {
      const out: RawNode = {
        type: 'ArrayPattern',
        loc: locOf(node),
        elements: node.elements.map(el =>
          el != null ? ctx.convertNode(el) : null,
        ),
        typeAnnotation:
          node.typeAnnotation != null
            ? ctx.convertTypeAnnotation(node.typeAnnotation)
            : null,
        range: rangeOf(node),
      };
      if (node.optional === true) {
        out.optional = true;
      }
      return out;
    }

    case 'RestElement': {
      const arg = ctx.convertNode(node.argument);
      attachTypeAndOptional(
        ctx,
        arg,
        node.argument,
        node,
        node.typeAnnotation,
        node.optional === true,
      );
      return {
        type: 'RestElement',
        loc: locOf(node),
        argument: arg,
        range: rangeOf(node),
      };
    }

    case 'AssignmentPattern': {
      const left = ctx.convertNode(node.left);
      attachTypeAndOptional(
        ctx,
        left,
        node.left,
        node,
        node.typeAnnotation,
        node.optional === true,
      );
      return {
        type: 'AssignmentPattern',
        loc: locOf(node),
        left,
        right: ctx.convertNode(node.right),
        range: rangeOf(node),
      };
    }

    case 'TSParameterProperty':
      return ctx.convertParameterProperty(node);

    case 'Decorator':
      return {
        type: 'Decorator',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        range: rangeOf(node),
      };

    // ---------- JSX ----------
    case 'JSXElement':
      return {
        type: 'JSXElement',
        loc: locOf(node),
        openingElement: ctx.convertNode(node.openingElement),
        children: node.children.map(c => ctx.convertNode(c)),
        closingElement:
          node.closingElement != null
            ? ctx.convertNode(node.closingElement)
            : null,
        range: rangeOf(node),
      };

    case 'JSXFragment':
      return {
        type: 'JSXFragment',
        loc: locOf(node),
        openingFragment: ctx.convertNode(node.openingFragment),
        children: node.children.map(c => ctx.convertNode(c)),
        closingFragment: ctx.convertNode(node.closingFragment),
        range: rangeOf(node),
      };

    case 'JSXOpeningElement':
      return {
        type: 'JSXOpeningElement',
        loc: locOf(node),
        name: ctx.convertNode(node.name),
        attributes: node.attributes.map(a => ctx.convertNode(a)),
        selfClosing: node.selfClosing === true,
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        range: rangeOf(node),
      };

    case 'JSXClosingElement':
      return {
        type: 'JSXClosingElement',
        loc: locOf(node),
        name: ctx.convertNode(node.name),
        range: rangeOf(node),
      };

    case 'JSXAttribute': {
      const val = node.value;
      const convertedValue =
        val == null
          ? null
          : val.type === 'Literal'
            ? convertLiteral(val, true)
            : ctx.convertNode(val);
      return {
        type: 'JSXAttribute',
        loc: locOf(node),
        name: ctx.convertNode(node.name),
        value: convertedValue,
        range: rangeOf(node),
      };
    }

    case 'JSXSpreadAttribute':
      return {
        type: 'JSXSpreadAttribute',
        loc: locOf(node),
        argument: ctx.convertNode(node.argument),
        range: rangeOf(node),
      };

    case 'JSXExpressionContainer':
      return {
        type: 'JSXExpressionContainer',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        range: rangeOf(node),
      };

    case 'JSXSpreadChild':
      return {
        type: 'JSXSpreadChild',
        loc: locOf(node),
        expression: ctx.convertNode(node.expression),
        range: rangeOf(node),
      };

    case 'JSXText':
      return {
        type: 'JSXText',
        loc: locOf(node),
        value: decodeJsxEntities(node.value),
        raw: node.raw ?? ctx.sourceText.slice(node.start, node.end),
        range: rangeOf(node),
      };

    case 'JSXMemberExpression':
      return {
        type: 'JSXMemberExpression',
        loc: locOf(node),
        object: ctx.convertNode(node.object),
        property: ctx.convertNode(node.property),
        range: rangeOf(node),
      };

    case 'JSXNamespacedName':
      return {
        type: 'JSXNamespacedName',
        loc: locOf(node),
        namespace: ctx.convertNode(node.namespace),
        name: ctx.convertNode(node.name),
        range: rangeOf(node),
      };

    case 'JSXIdentifier':
      return {
        type: 'JSXIdentifier',
        loc: locOf(node),
        name: node.name,
        range: rangeOf(node),
      };

    default:
      return null;
  }
}
