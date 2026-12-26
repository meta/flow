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

import type {Range} from 'flow-estree';
import type {
  OxcAnyPropertyDefinition,
  OxcFlowObjectTypeIndexer,
  OxcIdentifier,
  OxcNode,
  OxcSpan,
  OxcTSIndexSignature,
  OxcTSMappedType,
} from './OxcAST';
import type {ConverterContext, RawNode} from './converterUtils';

import {
  identNameSpan,
  isSymbolWellKnownComputedKey,
  locOf,
  makeIdent,
  makeVariance,
  makeVarianceAt,
  rangeOf,
  skipBackwardWsAndComments,
  skipClosingParensWsComments,
  skipWsAndComments,
  startsWithWord,
  subspanLoc,
  trimTrailingMemberSeparator,
} from './converterUtils';

export function convertMappedType(
  ctx: ConverterContext,
  node: OxcTSMappedType,
): RawNode {
  const keyNode = node.key;
  const keyTparam: RawNode = {
    type: 'TypeParameter',
    loc: locOf(keyNode),
    name: keyNode.name,
    const: false,
    bound: null,
    variance: null,
    default: null,
    usesExtendsBound: false,
    range: rangeOf(keyNode),
  };

  const readonlyVal = node.readonly;
  let variance: RawNode | null = null;
  let varianceOp: '+' | '-' | null = null;
  if (readonlyVal === '+' || readonlyVal === '-') {
    varianceOp = readonlyVal;
    let scanPos = skipWsAndComments(
      ctx.sourceText,
      node.start + 1,
      keyNode.start,
    );
    if (
      scanPos < keyNode.start &&
      (ctx.sourceText.charCodeAt(scanPos) === 43 ||
        ctx.sourceText.charCodeAt(scanPos) === 45)
    ) {
      scanPos = skipWsAndComments(ctx.sourceText, scanPos + 1, keyNode.start);
    }
    variance = startsWithWord(ctx.sourceText, scanPos, 'readonly')
      ? makeVarianceAt(ctx.sourceText, node, 'readonly', scanPos, scanPos + 8)
      : makeVariance('readonly', locOf(node), rangeOf(node));
  } else if (readonlyVal === true) {
    const scanPos = skipWsAndComments(
      ctx.sourceText,
      node.start + 1,
      keyNode.start,
    );
    if (ctx.sourceText.charCodeAt(scanPos) === 43) {
      variance = makeVarianceAt(
        ctx.sourceText,
        node,
        'plus',
        scanPos,
        scanPos + 1,
      );
    } else if (startsWithWord(ctx.sourceText, scanPos, 'readonly')) {
      variance = makeVarianceAt(
        ctx.sourceText,
        node,
        'readonly',
        scanPos,
        scanPos + 8,
      );
    } else {
      variance = makeVariance('readonly', locOf(node), rangeOf(node));
    }
  }

  const optVal = node.optional;
  const optional =
    optVal === '+'
      ? 'PlusOptional'
      : optVal === '-'
        ? 'MinusOptional'
        : optVal === true
          ? 'Optional'
          : null;

  const propStart = skipWsAndComments(
    ctx.sourceText,
    node.start + 1,
    keyNode.start,
  );
  let propEnd: number;
  let afterProp: number;
  if (node.typeAnnotation != null) {
    const rawPropEnd = node.typeAnnotation.end;
    afterProp = skipClosingParensWsComments(
      ctx.sourceText,
      rawPropEnd,
      node.end,
    );
    propEnd = rawPropEnd;
    if (afterProp > rawPropEnd) {
      const trimmedParenEnd = skipBackwardWsAndComments(
        ctx.sourceText,
        afterProp,
        rawPropEnd,
      );
      if (trimmedParenEnd > propEnd) {
        propEnd = trimmedParenEnd;
      }
    }
  } else {
    const beforeClose = skipBackwardWsAndComments(
      ctx.sourceText,
      Math.max(propStart, node.end - 1),
      propStart,
    );
    if (
      beforeClose > propStart &&
      (ctx.sourceText.charCodeAt(beforeClose - 1) === 44 ||
        ctx.sourceText.charCodeAt(beforeClose - 1) === 59)
    ) {
      afterProp = beforeClose - 1;
      propEnd = skipBackwardWsAndComments(ctx.sourceText, afterProp, propStart);
    } else {
      afterProp = beforeClose;
      propEnd = beforeClose;
    }
  }
  const mappedPropLoc = subspanLoc(ctx.sourceText, node, propStart, propEnd);
  const mappedPropRange: Range = [propStart, propEnd];

  const mappedProp: RawNode = {
    type: 'ObjectTypeMappedTypeProperty',
    loc: mappedPropLoc,
    keyTparam,
    propType:
      node.typeAnnotation != null
        ? ctx.convertTypeNode(node.typeAnnotation)
        : {type: 'AnyTypeAnnotation', loc: locOf(node), range: rangeOf(node)},
    sourceType: ctx.convertTypeNode(node.constraint),
    nameType: node.nameType != null ? ctx.convertTypeNode(node.nameType) : null,
    variance,
    varianceOp,
    optional,
    range: mappedPropRange,
  };

  const objOut: RawNode = {
    type: 'ObjectTypeAnnotation',
    loc: locOf(node),
    properties: [mappedProp],
    indexers: [],
    callProperties: [],
    internalSlots: [],
    inexact: false,
    exact: false,
    range: rangeOf(node),
  };
  if (afterProp < node.end) {
    const sepCh = ctx.sourceText.charCodeAt(afterProp);
    if (sepCh === 44) {
      objOut.separator = 'comma';
    } else if (sepCh === 59) {
      objOut.separator = 'semicolon';
    }
  }
  return objOut;
}

export function detectPropertyVariance(
  ctx: ConverterContext,
  node: OxcSpan,
  scanFrom: number,
  keyStart: number,
  isReadonly: boolean,
  isWriteonly: boolean,
): RawNode | null {
  const text = ctx.sourceText;
  const limit = Math.min(keyStart, node.end);
  let pos = skipWsAndComments(text, Math.max(scanFrom, node.start), limit);
  while (pos < limit) {
    const ch = text.charCodeAt(pos);
    if (ch === 43) {
      return makeVarianceAt(text, node, 'plus', pos, pos + 1);
    }
    if (ch === 45) {
      return makeVarianceAt(text, node, 'minus', pos, pos + 1);
    }
    if (startsWithWord(text, pos, 'readonly')) {
      return makeVarianceAt(text, node, 'readonly', pos, pos + 8);
    }
    if (startsWithWord(text, pos, 'writeonly')) {
      return makeVarianceAt(text, node, 'writeonly', pos, pos + 9);
    }
    let wordEnd = pos;
    while (wordEnd < limit) {
      const wc = text.charCodeAt(wordEnd);
      if ((wc >= 97 && wc <= 122) || (wc >= 65 && wc <= 90)) {
        wordEnd++;
      } else {
        break;
      }
    }
    if (wordEnd === pos) {
      break;
    }
    const word = text.slice(pos, wordEnd);
    if (
      word === 'static' ||
      word === 'proto' ||
      word === 'declare' ||
      word === 'abstract' ||
      word === 'override' ||
      word === 'accessor' ||
      word === 'public' ||
      word === 'private' ||
      word === 'protected'
    ) {
      pos = skipWsAndComments(text, wordEnd, limit);
      continue;
    }
    break;
  }
  if (!isReadonly && !isWriteonly) {
    return null;
  }
  if (isReadonly) {
    return makeVariance('readonly', locOf(node), rangeOf(node));
  }
  return makeVariance('writeonly', locOf(node), rangeOf(node));
}

function convertExprToQualifiedTypeof(
  ctx: ConverterContext,
  node: OxcNode,
): RawNode {
  if (node.type === 'Identifier') {
    return ctx.convertIdentifier(node);
  }
  if (node.type === 'MemberExpression' && node.computed !== true) {
    const prop = node.property;
    return {
      type: 'QualifiedTypeofIdentifier',
      loc: locOf(node),
      qualification: convertExprToQualifiedTypeof(ctx, node.object),
      id:
        prop.type === 'Identifier'
          ? ctx.convertIdentifier(prop)
          : makeIdent('_', locOf(prop), rangeOf(prop)),
      range: rangeOf(node),
    };
  }
  return makeIdent('_', locOf(node), rangeOf(node));
}

export function convertComputedKeyToFlowType(
  ctx: ConverterContext,
  node: OxcNode,
): RawNode {
  const loc = locOf(node);
  const range = rangeOf(node);

  switch (node.type) {
    case 'Identifier':
      return ctx.convertAnonymousIdentToType(node);

    case 'Literal': {
      if (typeof node.bigint === 'string') {
        const bigint = node.bigint;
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
          type: 'BigIntLiteralTypeAnnotation',
          loc,
          value,
          bigint,
          raw: node.raw ?? `${bigint}n`,
          range,
        };
      }
      const val = node.value;
      if (typeof val === 'string') {
        return {
          type: 'StringLiteralTypeAnnotation',
          loc,
          value: val,
          raw: node.raw ?? JSON.stringify(val),
          range,
        };
      }
      if (typeof val === 'number') {
        return {
          type: 'NumberLiteralTypeAnnotation',
          loc,
          value: val,
          raw: node.raw ?? String(val),
          range,
        };
      }
      if (typeof val === 'boolean') {
        return {
          type: 'BooleanLiteralTypeAnnotation',
          loc,
          value: val,
          raw: node.raw ?? (val ? 'true' : 'false'),
          range,
        };
      }
      if (val == null) {
        return {type: 'NullLiteralTypeAnnotation', loc, range};
      }
      return ctx.convertTypeNode(node);
    }

    case 'UnaryExpression': {
      if (node.operator === '-' && node.argument.type === 'Literal') {
        const arg = node.argument;
        const argBigint = arg.bigint;
        if (typeof argBigint === 'string') {
          const bigint = `-${argBigint}`;
          let value: bigint | null =
            typeof arg.value === 'bigint' ? -arg.value : null;
          if (value == null && typeof BigInt === 'function') {
            try {
              value = BigInt(bigint);
            } catch {
              value = null;
            }
          }
          return {
            type: 'BigIntLiteralTypeAnnotation',
            loc,
            value,
            bigint,
            raw: `-${arg.raw ?? `${argBigint}n`}`,
            range,
          };
        }
        if (typeof arg.value === 'number') {
          return {
            type: 'NumberLiteralTypeAnnotation',
            loc,
            value: -arg.value,
            raw: `-${arg.raw ?? String(arg.value)}`,
            range,
          };
        }
      }
      if (node.operator === 'typeof') {
        return {
          type: 'TypeofTypeAnnotation',
          loc,
          argument: convertExprToQualifiedTypeof(ctx, node.argument),
          range,
        };
      }
      return ctx.convertTypeNode(node);
    }

    case 'TSInstantiationExpression':
      return {
        type: 'GenericTypeAnnotation',
        loc,
        id: ctx.convertExprToTypeIdentifier(node.expression),
        typeArguments: ctx.convertTypeParameterInstantiation(
          node.typeArguments,
        ),
        range,
      };

    case 'MemberExpression':
      if (node.computed !== true) {
        return {
          type: 'GenericTypeAnnotation',
          loc,
          id: ctx.convertExprToTypeIdentifier(node),
          typeArguments: null,
          range,
        };
      }
      return ctx.convertTypeNode(node);

    case 'BinaryExpression': {
      if (node.operator === '|' || node.operator === '&') {
        const op = node.operator;
        const items: Array<RawNode> = [];
        const collect = (cur: OxcNode) => {
          if (cur.type === 'BinaryExpression' && cur.operator === op) {
            collect(cur.left);
            collect(cur.right);
          } else {
            items.push(convertComputedKeyToFlowType(ctx, cur));
          }
        };
        collect(node);
        return {
          type:
            op === '|' ? 'UnionTypeAnnotation' : 'IntersectionTypeAnnotation',
          loc,
          types: items,
          range,
        };
      }
      return ctx.convertTypeNode(node);
    }

    case 'TemplateLiteral':
      return {
        type: 'TemplateLiteralTypeAnnotation',
        loc,
        quasis: node.quasis.map(q => ctx.convertNode(q)),
        types: node.expressions.map(e => convertComputedKeyToFlowType(ctx, e)),
        range,
      };

    default:
      return ctx.convertTypeNode(node);
  }
}

function detectObjectTypeSeparator(
  sourceText: string,
  container: OxcSpan,
  members: ReadonlyArray<OxcNode>,
  inexact: boolean,
): 'comma' | 'semicolon' | null {
  for (let i = 0; i < members.length; i++) {
    const m = members[i];
    const lastCh = sourceText.charCodeAt(m.end - 1);
    if (lastCh === 59) {
      return 'semicolon';
    }
    if (lastCh === 44) {
      return 'comma';
    }
    const nextLimit =
      i + 1 < members.length ? members[i + 1].start : container.end;
    const after = skipWsAndComments(sourceText, m.end, nextLimit);
    if (after < nextLimit) {
      const ch = sourceText.charCodeAt(after);
      if (ch === 59) {
        return 'semicolon';
      }
      if (ch === 44) {
        return 'comma';
      }
    }
  }
  if (inexact) {
    const start =
      members.length > 0
        ? members[members.length - 1].end
        : container.start + 1;
    const dots = skipWsAndComments(sourceText, start, container.end);
    if (sourceText.startsWith('...', dots)) {
      const afterDots = skipWsAndComments(sourceText, dots + 3, container.end);
      if (afterDots < container.end) {
        const ch = sourceText.charCodeAt(afterDots);
        if (ch === 59) {
          return 'semicolon';
        }
        if (ch === 44) {
          return 'comma';
        }
      }
    }
  }
  return null;
}

export function convertTSIndexSignature(
  ctx: ConverterContext,
  member: OxcTSIndexSignature,
): RawNode {
  const first = member.parameters[0];
  const span = trimTrailingMemberSeparator(ctx.sourceText, member);
  let id: RawNode | null = null;
  let keyType: RawNode = {
    type: 'AnyTypeAnnotation',
    loc: span.loc,
    range: span.range,
  };
  if (first != null) {
    const ns = identNameSpan(ctx.sourceText, first);
    id = makeIdent(first.name, ns.loc, ns.range);
    if (first.typeAnnotation != null) {
      keyType = ctx.convertTypeNode(first.typeAnnotation.typeAnnotation);
    }
  }
  const valType = ctx.convertTypeNode(member.typeAnnotation.typeAnnotation);
  return {
    type: 'ObjectTypeIndexer',
    loc: span.loc,
    id,
    key: keyType,
    value: valType,
    static: member.static === true,
    variance: detectPropertyVariance(
      ctx,
      member,
      member.start,
      first != null ? first.start : member.end,
      member.readonly === true,
      false,
    ),
    optional: false,
    range: span.range,
  };
}

export function convertFlowObjectTypeIndexer(
  ctx: ConverterContext,
  member: OxcFlowObjectTypeIndexer,
): RawNode {
  const span = trimTrailingMemberSeparator(ctx.sourceText, member);
  const firstKeyStart = member.id != null ? member.id.start : member.key.start;
  return {
    type: 'ObjectTypeIndexer',
    loc: span.loc,
    id: member.id != null ? ctx.convertIdentifier(member.id) : null,
    key: ctx.convertTypeNode(member.key),
    value: ctx.convertTypeNode(member.value),
    static: member.static === true,
    variance: detectPropertyVariance(
      ctx,
      member,
      member.start,
      firstKeyStart,
      member.readonly === true,
      member.writeonly === true,
    ),
    optional: member.optional === true,
    range: span.range,
  };
}

function convertAmbientPropertyToObjectTypeProp(
  ctx: ConverterContext,
  p: OxcAnyPropertyDefinition,
): RawNode {
  const span = trimTrailingMemberSeparator(ctx.sourceText, p);
  const pKey = p.key;
  if (pKey.type === 'PrivateIdentifier') {
    return {
      type: 'ObjectTypePrivateField',
      loc: span.loc,
      key: ctx.convertPrivateIdentifier(pKey),
      range: span.range,
    };
  }
  const decorEnd =
    p.decorators.length > 0
      ? p.decorators[p.decorators.length - 1].end
      : p.start;
  const out: RawNode = {
    type: 'ObjectTypeProperty',
    loc: span.loc,
    key: ctx.convertNode(p.key),
    value:
      p.typeAnnotation != null
        ? ctx.convertTypeNode(p.typeAnnotation.typeAnnotation)
        : null,
    method: false,
    optional: p.optional === true,
    static: p.static === true,
    proto: false,
    variance: detectPropertyVariance(
      ctx,
      p,
      decorEnd,
      p.key.start,
      p.readonly === true,
      false,
    ),
    kind: 'init',
    range: span.range,
  };
  if (p.computed === true) {
    out.computed = true;
  }
  if (p.type === 'TSAbstractPropertyDefinition') {
    out.abstract = true;
  }
  if (p.override === true) {
    out.override = true;
  }
  if (p.accessibility != null) {
    out.tsAccessibility = p.accessibility;
  }
  if (p.value != null) {
    out.init = ctx.convertNode(p.value);
  }
  return out;
}

function extractInternalSlotId(key: OxcNode): OxcIdentifier | null {
  if (key.type !== 'ArrayExpression' || key.elements.length !== 1) {
    return null;
  }
  const first = key.elements[0];
  if (first != null && first.type === 'Identifier') {
    return first;
  }
  return null;
}

export function convertObjectTypeFromMembers(
  ctx: ConverterContext,
  members: ReadonlyArray<OxcNode>,
  container: OxcSpan,
  exact: boolean,
  inexact: boolean,
): RawNode {
  const properties: Array<RawNode> = [];
  const indexers: Array<RawNode> = [];
  const callProperties: Array<RawNode> = [];
  const internalSlots: Array<RawNode> = [];

  for (let i = 0; i < members.length; i++) {
    const m = members[i];
    switch (m.type) {
      case 'PropertyDefinition':
      case 'TSAbstractPropertyDefinition':
      case 'AccessorProperty':
      case 'TSAbstractAccessorProperty': {
        const slotId =
          m.computed === true && m.value == null
            ? extractInternalSlotId(m.key)
            : null;
        if (slotId != null) {
          const span = trimTrailingMemberSeparator(ctx.sourceText, m);
          internalSlots.push({
            type: 'ObjectTypeInternalSlot',
            loc: span.loc,
            id: ctx.convertIdentifier(slotId),
            optional: m.optional === true,
            static: m.static === true,
            method: false,
            value:
              m.typeAnnotation != null
                ? ctx.convertTypeNode(m.typeAnnotation.typeAnnotation)
                : {
                    type: 'AnyTypeAnnotation',
                    loc: span.loc,
                    range: span.range,
                  },
            range: span.range,
          });
          break;
        }
        if (
          !ctx.isTsFile &&
          m.computed === true &&
          m.value == null &&
          !isSymbolWellKnownComputedKey(m.key)
        ) {
          const span = trimTrailingMemberSeparator(ctx.sourceText, m);
          const decorEnd =
            m.decorators.length > 0
              ? m.decorators[m.decorators.length - 1].end
              : m.start;
          indexers.push({
            type: 'ObjectTypeIndexer',
            loc: span.loc,
            id: null,
            key: convertComputedKeyToFlowType(ctx, m.key),
            value:
              m.typeAnnotation != null
                ? ctx.convertTypeNode(m.typeAnnotation.typeAnnotation)
                : {
                    type: 'AnyTypeAnnotation',
                    loc: span.loc,
                    range: span.range,
                  },
            static: m.static === true,
            variance: detectPropertyVariance(
              ctx,
              m,
              decorEnd,
              m.key.start,
              m.readonly === true,
              false,
            ),
            optional: m.optional === true,
            range: span.range,
          });
        } else {
          properties.push(convertAmbientPropertyToObjectTypeProp(ctx, m));
        }
        break;
      }

      case 'TSPropertySignature': {
        const span = trimTrailingMemberSeparator(ctx.sourceText, m);
        const slotId =
          m.computed === true ? extractInternalSlotId(m.key) : null;
        if (slotId != null) {
          internalSlots.push({
            type: 'ObjectTypeInternalSlot',
            loc: span.loc,
            id: ctx.convertIdentifier(slotId),
            optional: m.optional === true,
            static: m.static === true,
            method: false,
            value:
              m.typeAnnotation != null
                ? ctx.convertTypeNode(m.typeAnnotation.typeAnnotation)
                : {
                    type: 'AnyTypeAnnotation',
                    loc: span.loc,
                    range: span.range,
                  },
            range: span.range,
          });
          break;
        }
        if (
          !ctx.isTsFile &&
          m.computed === true &&
          !isSymbolWellKnownComputedKey(m.key)
        ) {
          indexers.push({
            type: 'ObjectTypeIndexer',
            loc: span.loc,
            id: null,
            key: convertComputedKeyToFlowType(ctx, m.key),
            value:
              m.typeAnnotation != null
                ? ctx.convertTypeNode(m.typeAnnotation.typeAnnotation)
                : {
                    type: 'AnyTypeAnnotation',
                    loc: span.loc,
                    range: span.range,
                  },
            static: m.static === true,
            variance: detectPropertyVariance(
              ctx,
              m,
              m.start,
              m.key.start,
              m.readonly === true,
              false,
            ),
            optional: m.optional === true,
            range: span.range,
          });
          break;
        }
        const out: RawNode = {
          type: 'ObjectTypeProperty',
          loc: span.loc,
          key: ctx.convertNode(m.key),
          value:
            m.typeAnnotation != null
              ? ctx.convertTypeNode(m.typeAnnotation.typeAnnotation)
              : null,
          method: false,
          optional: m.optional === true,
          static: m.static === true,
          proto: false,
          variance: detectPropertyVariance(
            ctx,
            m,
            m.start,
            m.key.start,
            m.readonly === true,
            false,
          ),
          kind: 'init',
          range: span.range,
        };
        if (m.computed === true) {
          out.computed = true;
        }
        properties.push(out);
        break;
      }

      case 'MethodDefinition':
      case 'TSAbstractMethodDefinition': {
        const span = trimTrailingMemberSeparator(ctx.sourceText, m);
        const slotId =
          m.computed === true ? extractInternalSlotId(m.key) : null;
        if (slotId != null) {
          internalSlots.push({
            type: 'ObjectTypeInternalSlot',
            loc: span.loc,
            id: ctx.convertIdentifier(slotId),
            optional: m.optional === true,
            static: m.static === true,
            method: true,
            value: ctx.convertCallableToFunctionType(m.value, span),
            range: span.range,
          });
          break;
        }
        const isAccessor = m.kind === 'get' || m.kind === 'set';
        const out: RawNode = {
          type: 'ObjectTypeProperty',
          loc: span.loc,
          key: ctx.convertNode(m.key),
          value: ctx.convertCallableToFunctionType(m.value, span),
          method: !isAccessor,
          optional: m.optional === true,
          static: m.static === true,
          proto: false,
          variance: null,
          kind: isAccessor ? m.kind : 'init',
          range: span.range,
        };
        if (m.computed === true) {
          out.computed = true;
        }
        if (m.type === 'TSAbstractMethodDefinition') {
          out.abstract = true;
        }
        if (m.override === true) {
          out.override = true;
        }
        if (m.accessibility != null) {
          out.tsAccessibility = m.accessibility;
        }
        properties.push(out);
        break;
      }

      case 'TSMethodSignature': {
        const span = trimTrailingMemberSeparator(ctx.sourceText, m);
        const slotId =
          m.computed === true ? extractInternalSlotId(m.key) : null;
        if (slotId != null) {
          internalSlots.push({
            type: 'ObjectTypeInternalSlot',
            loc: span.loc,
            id: ctx.convertIdentifier(slotId),
            optional: m.optional === true,
            static: m.static === true,
            method: true,
            value: ctx.convertCallableToFunctionType(m, span),
            range: span.range,
          });
          break;
        }
        const isAccessor = m.kind === 'get' || m.kind === 'set';
        const out: RawNode = {
          type: 'ObjectTypeProperty',
          loc: span.loc,
          key: ctx.convertNode(m.key),
          value: ctx.convertCallableToFunctionType(m, span),
          method: !isAccessor,
          optional: m.optional === true,
          static: m.static === true,
          proto: false,
          variance: null,
          kind: isAccessor ? m.kind : 'init',
          range: span.range,
        };
        if (m.computed === true) {
          out.computed = true;
        }
        properties.push(out);
        break;
      }

      case 'TSIndexSignature':
        indexers.push(convertTSIndexSignature(ctx, m));
        break;

      case 'TSCallSignatureDeclaration': {
        const span = trimTrailingMemberSeparator(ctx.sourceText, m);
        callProperties.push({
          type: 'ObjectTypeCallProperty',
          loc: span.loc,
          value: ctx.convertCallableToFunctionType(m, span),
          static: false,
          range: span.range,
        });
        break;
      }

      case 'TSConstructSignatureDeclaration': {
        const span = trimTrailingMemberSeparator(ctx.sourceText, m);
        const newEnd = startsWithWord(ctx.sourceText, m.start, 'new')
          ? m.start + 3
          : span.range[1];
        properties.push({
          type: 'ObjectTypeProperty',
          loc: span.loc,
          key: makeIdent(
            'new',
            subspanLoc(ctx.sourceText, m, m.start, newEnd),
            [m.start, newEnd],
          ),
          value: ctx.convertCallableToFunctionType(m, span),
          method: true,
          optional: false,
          static: false,
          proto: false,
          variance: null,
          kind: 'init',
          range: span.range,
        });
        break;
      }

      case 'FlowObjectTypeProperty': {
        const span = trimTrailingMemberSeparator(ctx.sourceText, m);
        const out: RawNode = {
          type: 'ObjectTypeProperty',
          loc: span.loc,
          key: ctx.convertNode(m.key),
          value: m.value != null ? ctx.convertTypeNode(m.value) : null,
          method: m.method === true,
          optional: m.optional === true,
          static: m.static === true,
          proto: m.proto === true,
          variance: detectPropertyVariance(
            ctx,
            m,
            m.start,
            m.key.start,
            m.readonly === true,
            m.writeonly === true,
          ),
          kind: m.kind === 'get' || m.kind === 'set' ? m.kind : 'init',
          range: span.range,
        };
        if (m.computed === true) {
          out.computed = true;
        }
        if (m.abstract === true) {
          out.abstract = true;
        }
        if (m.override === true) {
          out.override = true;
        }
        if (m.accessibility != null) {
          out.tsAccessibility = m.accessibility;
        }
        properties.push(out);
        break;
      }

      case 'FlowObjectTypeSpreadProperty':
        properties.push({
          type: 'ObjectTypeSpreadProperty',
          loc: locOf(m),
          argument: ctx.convertTypeNode(m.argument),
          range: rangeOf(m),
        });
        break;

      case 'FlowObjectTypeIndexer':
        indexers.push(convertFlowObjectTypeIndexer(ctx, m));
        break;

      case 'FlowObjectTypeCallProperty': {
        const span = trimTrailingMemberSeparator(ctx.sourceText, m);
        callProperties.push({
          type: 'ObjectTypeCallProperty',
          loc: span.loc,
          value: ctx.convertFlowFunctionType(m.value),
          static: m.static === true,
          range: span.range,
        });
        break;
      }

      case 'FlowObjectTypeInternalSlot':
        internalSlots.push({
          type: 'ObjectTypeInternalSlot',
          loc: locOf(m),
          id: ctx.convertIdentifier(m.id),
          optional: m.optional === true,
          static: m.static === true,
          method: m.method === true,
          value: ctx.convertTypeNode(m.value),
          range: rangeOf(m),
        });
        break;

      default:
        break;
    }
  }

  const out: RawNode = {
    type: 'ObjectTypeAnnotation',
    loc: locOf(container),
    properties,
    indexers,
    callProperties,
    internalSlots,
    inexact,
    exact,
    range: rangeOf(container),
  };
  const separator = detectObjectTypeSeparator(
    ctx.sourceText,
    container,
    members,
    inexact,
  );
  if (separator != null) {
    out.separator = separator;
  }
  return out;
}
