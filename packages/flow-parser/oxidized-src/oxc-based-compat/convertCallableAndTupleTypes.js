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

import type {
  OxcCallableSignature,
  OxcFlowComponentType,
  OxcFlowFunctionType,
  OxcIdentifier,
  OxcNode,
  OxcSpan,
  OxcTSTypeAnnotation,
} from './OxcAST';
import type {ConverterContext, RawNode, TrimmedSpan} from './converterUtils';

import {
  attachTypeAndOptional,
  identNameSpan,
  locOf,
  makeIdent,
  makeVarianceAt,
  rangeOf,
  skipClosingParensWsComments,
  skipWsAndComments,
  startsWithWord,
  subspanLoc,
  trimTrailingMemberSeparator,
} from './converterUtils';

function detectTupleElementVariance(
  sourceText: string,
  el: OxcSpan,
  labelStart: number,
): RawNode | null {
  const limit = Math.min(labelStart, el.end);
  const start = skipWsAndComments(sourceText, el.start, limit);
  if (start >= limit) {
    return null;
  }
  const ch = sourceText.charCodeAt(start);
  if (ch === 43) {
    return makeVarianceAt(sourceText, el, 'plus', start, start + 1);
  }
  if (ch === 45) {
    return makeVarianceAt(sourceText, el, 'minus', start, start + 1);
  }
  if (startsWithWord(sourceText, start, 'readonly')) {
    return makeVarianceAt(sourceText, el, 'readonly', start, start + 8);
  }
  if (startsWithWord(sourceText, start, 'writeonly')) {
    return makeVarianceAt(sourceText, el, 'writeonly', start, start + 9);
  }
  return null;
}

export function convertTupleElement(
  ctx: ConverterContext,
  el: OxcNode,
): RawNode {
  if (el.type === 'TSRestType') {
    const inner = el.typeAnnotation;
    if (inner.type === 'TSNamedTupleMember') {
      return {
        type: 'TupleTypeSpreadElement',
        loc: locOf(el),
        label: ctx.convertIdentifier(inner.label),
        typeAnnotation: ctx.convertTypeNode(inner.elementType),
        range: rangeOf(el),
      };
    }
    return {
      type: 'TupleTypeSpreadElement',
      loc: locOf(el),
      label: null,
      typeAnnotation: ctx.convertTypeNode(inner),
      range: rangeOf(el),
    };
  }

  if (el.type === 'TSNamedTupleMember') {
    const elemType = el.elementType;
    if (elemType.type === 'TSRestType') {
      return {
        type: 'TupleTypeSpreadElement',
        loc: locOf(el),
        label: ctx.convertIdentifier(el.label),
        typeAnnotation: ctx.convertTypeNode(elemType.typeAnnotation),
        range: rangeOf(el),
      };
    }
    return {
      type: 'TupleTypeLabeledElement',
      loc: locOf(el),
      label: ctx.convertIdentifier(el.label),
      elementType: ctx.convertTypeNode(elemType),
      variance: detectTupleElementVariance(ctx.sourceText, el, el.label.start),
      optional: el.optional === true,
      range: rangeOf(el),
    };
  }

  if (el.type === 'TSOptionalType') {
    return {
      type: 'TupleTypeElement',
      loc: locOf(el),
      elementType: ctx.convertTypeNode(el.typeAnnotation),
      optional: true,
      range: rangeOf(el),
    };
  }

  return ctx.convertTypeNode(el);
}

export function isInexactTuple(
  ctx: ConverterContext,
  node: OxcSpan,
  elems: ReadonlyArray<OxcNode>,
): boolean {
  const scanStart =
    elems.length > 0 ? elems[elems.length - 1].end : node.start + 1;
  let pos = skipClosingParensWsComments(ctx.sourceText, scanStart, node.end);
  if (pos < node.end && ctx.sourceText.charCodeAt(pos) === 44) {
    pos = skipWsAndComments(ctx.sourceText, pos + 1, node.end);
  }
  return ctx.sourceText.startsWith('...', pos);
}

export function convertFlowFunctionType(
  ctx: ConverterContext,
  node: OxcFlowFunctionType,
): RawNode {
  const params = node.params.map(p => ({
    type: 'FunctionTypeParam',
    loc: locOf(p),
    name: p.name != null ? ctx.convertIdentifier(p.name) : null,
    typeAnnotation: ctx.convertTypeNode(p.typeAnnotation),
    optional: p.optional === true,
    range: rangeOf(p),
  }));
  const restNode = node.rest;
  const rest =
    restNode != null
      ? {
          type: 'FunctionTypeParam',
          loc: locOf(restNode),
          name:
            restNode.name != null ? ctx.convertIdentifier(restNode.name) : null,
          typeAnnotation: ctx.convertTypeNode(restNode.typeAnnotation),
          optional: restNode.optional === true,
          range: rangeOf(restNode),
        }
      : null;
  const returnType = ctx.convertTypeNode(node.returnType);
  const typeParameters =
    node.typeParameters != null
      ? ctx.convertTypeParameterDeclaration(node.typeParameters)
      : null;

  if (node.hook === true) {
    return {
      type: 'HookTypeAnnotation',
      loc: locOf(node),
      params,
      returnType,
      rest,
      typeParameters,
      range: rangeOf(node),
    };
  }

  let thisParam: RawNode | null = null;
  const tp = node.thisParam;
  if (tp != null) {
    const ta =
      tp.typeAnnotation != null
        ? ctx.convertTypeNode(tp.typeAnnotation.typeAnnotation)
        : {type: 'AnyTypeAnnotation', loc: locOf(tp), range: rangeOf(tp)};
    thisParam = {
      type: 'FunctionTypeParam',
      loc: locOf(tp),
      name: null,
      typeAnnotation: ta,
      optional: false,
      range: rangeOf(tp),
    };
  }

  return {
    type: 'FunctionTypeAnnotation',
    loc: locOf(node),
    params,
    this: thisParam,
    returnType,
    rest,
    typeParameters,
    range: rangeOf(node),
  };
}

export function convertAnonymousIdentToType(
  ctx: ConverterContext,
  p: OxcIdentifier,
): RawNode {
  const loc = locOf(p);
  const range = rangeOf(p);
  switch (p.name) {
    case 'string':
      return {type: 'StringTypeAnnotation', loc, range};
    case 'number':
      return {type: 'NumberTypeAnnotation', loc, range};
    case 'boolean':
      return {type: 'BooleanTypeAnnotation', loc, range};
    case 'symbol':
      return {type: 'SymbolTypeAnnotation', loc, range};
    case 'bigint':
      return {type: 'BigIntTypeAnnotation', loc, range};
    case 'any':
      return {type: 'AnyTypeAnnotation', loc, range};
    case 'unknown':
      return {type: 'UnknownTypeAnnotation', loc, range};
    case 'never':
      return {type: 'NeverTypeAnnotation', loc, range};
    case 'void':
      return {type: 'VoidTypeAnnotation', loc, range};
    case 'undefined':
      return {type: 'UndefinedTypeAnnotation', loc, range};
    case 'null':
      return {type: 'NullLiteralTypeAnnotation', loc, range};
    case 'this':
      return {type: 'ThisTypeAnnotation', loc, range};
    case 'bool':
      if (!ctx.isTsFile) {
        return {type: 'BooleanTypeAnnotation', loc, range};
      }
      break;
    case 'mixed':
      if (!ctx.isTsFile) {
        return {type: 'MixedTypeAnnotation', loc, range};
      }
      break;
    case 'empty':
      if (!ctx.isTsFile) {
        return {type: 'EmptyTypeAnnotation', loc, range};
      }
      break;
    default:
      break;
  }
  return {
    type: 'GenericTypeAnnotation',
    loc,
    id: makeIdent(p.name, loc, range),
    typeArguments: null,
    range,
  };
}

function convertAnonymousParamToType(
  ctx: ConverterContext,
  node: OxcNode,
): RawNode {
  if (node.type === 'Identifier') {
    return convertAnonymousIdentToType(ctx, node);
  }
  if (node.type === 'ArrayPattern') {
    const elems: Array<RawNode> = [];
    for (let i = 0; i < node.elements.length; i++) {
      const el = node.elements[i];
      if (el != null) {
        elems.push(convertAnonymousParamToType(ctx, el));
      }
    }
    return {
      type: 'TupleTypeAnnotation',
      loc: locOf(node),
      elementTypes: elems,
      inexact: false,
      range: rangeOf(node),
    };
  }
  return ctx.convertComputedKeyToFlowType(node);
}

export function convertCallableToFunctionType(
  ctx: ConverterContext,
  node: OxcCallableSignature,
  span?: TrimmedSpan,
): RawNode {
  const rawParams = node.params;
  const params: Array<RawNode> = [];
  let thisParam: RawNode | null = null;
  let rest: RawNode | null = null;

  for (let i = 0; i < rawParams.length; i++) {
    const p = rawParams[i];
    if (i === 0 && p.type === 'Identifier' && p.name === 'this') {
      const thisTa = p.typeAnnotation;
      if (thisTa != null) {
        thisParam = {
          type: 'FunctionTypeParam',
          loc: locOf(p),
          name: null,
          typeAnnotation: ctx.convertTypeNode(thisTa.typeAnnotation),
          optional: false,
          range: rangeOf(p),
        };
        continue;
      }
    }

    if (p.type === 'RestElement') {
      const arg = p.argument;
      const restTa = p.typeAnnotation;
      if (
        restTa != null &&
        (arg.type === 'ObjectPattern' || arg.type === 'ArrayPattern')
      ) {
        const convertedArg = ctx.convertNode(arg);
        attachTypeAndOptional(
          ctx,
          convertedArg,
          arg,
          p,
          restTa,
          p.optional === true,
        );
        rest = convertedArg;
        continue;
      }
      const restStart = arg.start >= p.start ? arg.start : p.start;
      if (restTa == null) {
        rest = {
          type: 'FunctionTypeParam',
          loc: subspanLoc(ctx.sourceText, p, restStart, p.end),
          name: null,
          typeAnnotation: convertAnonymousParamToType(ctx, arg),
          optional: false,
          range: [restStart, p.end],
        };
        continue;
      }
      let argName: RawNode | null = null;
      if (arg.type === 'Identifier') {
        const ns = identNameSpan(ctx.sourceText, arg);
        argName = makeIdent(arg.name, ns.loc, ns.range, null, false);
      }
      rest = {
        type: 'FunctionTypeParam',
        loc: subspanLoc(ctx.sourceText, p, restStart, p.end),
        name: argName,
        typeAnnotation: ctx.convertTypeNode(restTa.typeAnnotation),
        optional: false,
        range: [restStart, p.end],
      };
      continue;
    }

    if (p.type === 'Identifier') {
      const identTa = p.typeAnnotation;
      if (identTa == null) {
        params.push({
          type: 'FunctionTypeParam',
          loc: locOf(p),
          name: null,
          typeAnnotation: convertAnonymousIdentToType(ctx, p),
          optional: p.optional === true,
          range: rangeOf(p),
        });
      } else {
        const ns = identNameSpan(ctx.sourceText, p);
        params.push({
          type: 'FunctionTypeParam',
          loc: locOf(p),
          name: makeIdent(p.name, ns.loc, ns.range),
          typeAnnotation: ctx.convertTypeNode(identTa.typeAnnotation),
          optional: p.optional === true,
          range: rangeOf(p),
        });
      }
      continue;
    }

    if (p.type === 'ObjectPattern' || p.type === 'ArrayPattern') {
      params.push(ctx.convertNode(p));
      continue;
    }

    let paramTypeAnnot: OxcTSTypeAnnotation | null = null;
    let paramOptional = false;
    if (p.type === 'AssignmentPattern') {
      paramTypeAnnot = p.typeAnnotation ?? null;
      paramOptional = p.optional === true;
    }
    const ta =
      paramTypeAnnot != null
        ? ctx.convertTypeNode(paramTypeAnnot.typeAnnotation)
        : {type: 'AnyTypeAnnotation', loc: locOf(p), range: rangeOf(p)};
    params.push({
      type: 'FunctionTypeParam',
      loc: locOf(p),
      name: null,
      typeAnnotation: ta,
      optional: paramOptional,
      range: rangeOf(p),
    });
  }

  const rt = node.returnType;
  const returnType = rt != null ? ctx.convertTypeNode(rt.typeAnnotation) : null;

  const fnSpan = span ?? trimTrailingMemberSeparator(ctx.sourceText, node);
  return {
    type: 'FunctionTypeAnnotation',
    loc: fnSpan.loc,
    params,
    this: thisParam,
    returnType,
    rest,
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    range: [fnSpan.range[0], fnSpan.range[1]],
  };
}

export function convertCallableToHookType(
  ctx: ConverterContext,
  node: OxcCallableSignature,
): RawNode {
  const fn = convertCallableToFunctionType(ctx, node);
  return {
    type: 'HookTypeAnnotation',
    loc: fn.loc,
    params: fn.params,
    returnType: fn.returnType,
    rest: fn.rest,
    typeParameters: fn.typeParameters,
    range: fn.range,
  };
}

export function convertFlowComponentType(
  ctx: ConverterContext,
  node: OxcFlowComponentType,
): RawNode {
  const params = node.params.map(p => ({
    type: 'ComponentTypeParameter',
    loc: locOf(p),
    name:
      p.name.type === 'Literal'
        ? ctx.convertLiteral(p.name, false)
        : ctx.convertIdentifier(p.name),
    typeAnnotation: ctx.convertTypeNode(p.typeAnnotation),
    optional: p.optional === true,
    range: rangeOf(p),
  }));
  const restNode = node.rest;
  const rest =
    restNode != null
      ? {
          type: 'ComponentTypeParameter',
          loc: locOf(restNode),
          name:
            restNode.argument != null
              ? ctx.convertIdentifier(restNode.argument)
              : null,
          typeAnnotation: ctx.convertTypeNode(restNode.typeAnnotation),
          optional: restNode.optional === true,
          range: rangeOf(restNode),
        }
      : null;
  return {
    type: 'ComponentTypeAnnotation',
    loc: locOf(node),
    params,
    rest,
    rendersType:
      node.renders != null ? ctx.convertRendersType(node.renders) : null,
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    range: rangeOf(node),
  };
}
