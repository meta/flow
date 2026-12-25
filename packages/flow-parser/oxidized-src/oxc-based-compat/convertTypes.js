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

import type {Range, SourceLocation} from 'flow-estree';
import type {
  OxcFlowRendersType,
  OxcNode,
  OxcSpan,
  OxcTSClassImplements,
  OxcTSImportType,
  OxcTSInterfaceHeritage,
  OxcTSLiteralType,
  OxcTSTypeAnnotation,
  OxcTSTypeParameter,
  OxcTSTypeParameterDeclaration,
  OxcTSTypeParameterInstantiation,
} from './OxcAST';
import type {ConverterContext, RawNode} from './converterUtils';

import {
  locOf,
  makeIdent,
  makeVariance,
  makeVarianceAt,
  rangeOf,
  skipWsAndComments,
  startsWithWord,
  subspanLoc,
} from './converterUtils';

export function convertTypeAnnotation(
  ctx: ConverterContext,
  node: OxcTSTypeAnnotation,
): RawNode {
  return {
    type: 'TypeAnnotation',
    loc: locOf(node),
    typeAnnotation: ctx.convertTypeNode(node.typeAnnotation),
    range: rangeOf(node),
  };
}

export function convertTypeParameterDeclaration(
  ctx: ConverterContext,
  node: OxcTSTypeParameterDeclaration,
): RawNode {
  return {
    type: 'TypeParameterDeclaration',
    loc: locOf(node),
    params: node.params.map(p => ctx.convertTypeParameter(p)),
    range: rangeOf(node),
  };
}

export function convertTypeParameter(
  ctx: ConverterContext,
  p: OxcTSTypeParameter,
  isInfer: boolean = false,
): RawNode {
  let variance: RawNode | null = null;
  if (p.in === true || p.out === true) {
    let pos = skipWsAndComments(ctx.sourceText, p.start, p.name.start);
    if (startsWithWord(ctx.sourceText, pos, 'const')) {
      pos = skipWsAndComments(ctx.sourceText, pos + 5, p.name.start);
    }
    if (p.in === true && p.out === true) {
      if (startsWithWord(ctx.sourceText, pos, 'in')) {
        const afterIn = skipWsAndComments(
          ctx.sourceText,
          pos + 2,
          p.name.start,
        );
        const endPos = startsWithWord(ctx.sourceText, afterIn, 'out')
          ? afterIn + 3
          : pos + 2;
        variance = makeVarianceAt(ctx.sourceText, p, 'in out', pos, endPos);
      } else {
        variance = makeVariance('in out', locOf(p), rangeOf(p));
      }
    } else if (p.out === true) {
      if (ctx.sourceText.charCodeAt(pos) === 43) {
        variance = makeVarianceAt(ctx.sourceText, p, 'plus', pos, pos + 1);
      } else if (startsWithWord(ctx.sourceText, pos, 'out')) {
        variance = makeVarianceAt(ctx.sourceText, p, 'out', pos, pos + 3);
      } else {
        variance = makeVariance('out', locOf(p), rangeOf(p));
      }
    } else if (p.in === true) {
      if (ctx.sourceText.charCodeAt(pos) === 45) {
        variance = makeVarianceAt(ctx.sourceText, p, 'minus', pos, pos + 1);
      } else if (startsWithWord(ctx.sourceText, pos, 'in')) {
        variance = makeVarianceAt(ctx.sourceText, p, 'in', pos, pos + 2);
      } else {
        variance = makeVariance('in', locOf(p), rangeOf(p));
      }
    }
  }

  let usesExtendsBound = isInfer;
  let bound: RawNode | null = null;
  const constraint = p.constraint;
  if (constraint != null) {
    bound = ctx.convertTypeNode(constraint);
    const between = skipWsAndComments(
      ctx.sourceText,
      p.name.end,
      constraint.start,
    );
    usesExtendsBound = startsWithWord(ctx.sourceText, between, 'extends');
  }

  return {
    type: 'TypeParameter',
    loc: locOf(p),
    name: p.name.name,
    const: p.const === true,
    bound,
    variance,
    default: p.default != null ? ctx.convertTypeNode(p.default) : null,
    usesExtendsBound,
    range: rangeOf(p),
  };
}

export function convertTypeParameterInstantiation(
  ctx: ConverterContext,
  node: OxcTSTypeParameterInstantiation,
): RawNode {
  return {
    type: 'TypeParameterInstantiation',
    loc: locOf(node),
    params: node.params.map(p => ctx.convertTypeNode(p)),
    range: rangeOf(node),
  };
}

export function convertInterfaceExtends(
  ctx: ConverterContext,
  node: OxcTSInterfaceHeritage,
): RawNode {
  return {
    type: 'InterfaceExtends',
    loc: locOf(node),
    id: ctx.convertExprToTypeIdentifier(node.expression),
    typeArguments:
      node.typeArguments != null
        ? ctx.convertTypeParameterInstantiation(node.typeArguments)
        : null,
    range: rangeOf(node),
  };
}

export function convertClassImplements(
  ctx: ConverterContext,
  node: OxcTSClassImplements,
): RawNode {
  return {
    type: 'ClassImplements',
    loc: locOf(node),
    id: ctx.convertExprToTypeIdentifier(node.expression),
    typeArguments:
      node.typeArguments != null
        ? ctx.convertTypeParameterInstantiation(node.typeArguments)
        : null,
    range: rangeOf(node),
  };
}

export function convertExprToTypeIdentifier(
  ctx: ConverterContext,
  node: OxcNode,
): RawNode {
  if (node.type === 'TSQualifiedName') {
    return ctx.convertTSTypeName(node);
  }
  if (node.type === 'MemberExpression') {
    return {
      type: 'QualifiedTypeIdentifier',
      loc: locOf(node),
      qualification: convertExprToTypeIdentifier(ctx, node.object),
      id:
        node.property.type === 'Identifier'
          ? ctx.convertIdentifier(node.property)
          : makeIdent('_', locOf(node.property), rangeOf(node.property)),
      range: rangeOf(node),
    };
  }
  if (node.type === 'Identifier') {
    return ctx.convertIdentifier(node);
  }
  if (node.type === 'ThisExpression') {
    return makeIdent('this', locOf(node), rangeOf(node));
  }
  return makeIdent('_', locOf(node), rangeOf(node));
}

export function convertTSTypeName(
  ctx: ConverterContext,
  node: OxcNode,
): RawNode {
  if (node.type === 'TSQualifiedName') {
    return {
      type: 'QualifiedTypeIdentifier',
      loc: locOf(node),
      qualification: convertTSTypeName(ctx, node.left),
      id: ctx.convertIdentifier(node.right),
      range: rangeOf(node),
    };
  }
  if (node.type === 'Identifier') {
    return ctx.convertIdentifier(node);
  }
  if (node.type === 'ThisExpression') {
    return makeIdent('this', locOf(node), rangeOf(node));
  }
  return makeIdent('_', locOf(node), rangeOf(node));
}

function importTypeSpan(
  sourceText: string,
  node: OxcTSImportType,
): Readonly<{loc: SourceLocation, range: Range}> {
  const searchEnd =
    node.qualifier != null
      ? node.qualifier.start
      : node.typeArguments != null
        ? node.typeArguments.start
        : node.end;
  let pos = skipWsAndComments(
    sourceText,
    node.options != null ? node.options.end : node.source.end,
    searchEnd,
  );
  if (pos < searchEnd && sourceText.charCodeAt(pos) === 44) {
    pos = skipWsAndComments(sourceText, pos + 1, searchEnd);
  }
  if (pos < searchEnd && sourceText.charCodeAt(pos) === 41) {
    const end = pos + 1;
    return {
      loc: subspanLoc(sourceText, node, node.start, end),
      range: [node.start, end],
    };
  }
  return {loc: locOf(node), range: rangeOf(node)};
}

function attachImportQualifier(
  ctx: ConverterContext,
  importNode: OxcSpan,
  root: RawNode,
  qualifier: OxcNode,
  qualifiedType: 'QualifiedTypeIdentifier' | 'QualifiedTypeofIdentifier',
): RawNode {
  const qLoc = {
    source: importNode.loc.source,
    start: importNode.loc.start,
    end: qualifier.loc.end,
  };
  const qRange: Range = [importNode.start, qualifier.end];
  if (qualifier.type === 'TSQualifiedName') {
    return {
      type: qualifiedType,
      loc: qLoc,
      qualification: attachImportQualifier(
        ctx,
        importNode,
        root,
        qualifier.left,
        qualifiedType,
      ),
      id: ctx.convertIdentifier(qualifier.right),
      range: qRange,
    };
  }
  return {
    type: qualifiedType,
    loc: qLoc,
    qualification: root,
    id:
      qualifier.type === 'Identifier'
        ? ctx.convertIdentifier(qualifier)
        : makeIdent('_', locOf(qualifier), rangeOf(qualifier)),
    range: qRange,
  };
}

function convertTypeofExprName(ctx: ConverterContext, node: OxcNode): RawNode {
  if (node.type === 'TSQualifiedName') {
    return {
      type: 'QualifiedTypeofIdentifier',
      loc: locOf(node),
      qualification: convertTypeofExprName(ctx, node.left),
      id: ctx.convertIdentifier(node.right),
      range: rangeOf(node),
    };
  }
  if (node.type === 'TSImportType') {
    const impSpan = importTypeSpan(ctx.sourceText, node);
    const importType: RawNode = {
      type: 'ImportType',
      loc: impSpan.loc,
      source: ctx.convertLiteral(node.source, false),
      range: impSpan.range,
    };
    if (node.qualifier != null) {
      return attachImportQualifier(
        ctx,
        node,
        importType,
        node.qualifier,
        'QualifiedTypeofIdentifier',
      );
    }
    return importType;
  }
  if (node.type === 'Identifier') {
    return ctx.convertIdentifier(node);
  }
  if (node.type === 'ThisExpression') {
    return makeIdent('this', locOf(node), rangeOf(node));
  }
  return makeIdent('_', locOf(node), rangeOf(node));
}

export function convertRendersType(
  ctx: ConverterContext,
  node: OxcFlowRendersType,
): RawNode {
  const operator =
    node.operator === 'maybe'
      ? 'renders?'
      : node.operator === 'star'
        ? 'renders*'
        : 'renders';
  return {
    type: 'TypeOperator',
    loc: locOf(node),
    operator,
    typeAnnotation: ctx.convertTypeNode(node.typeAnnotation),
    range: rangeOf(node),
  };
}

export function convertLiteralType(
  ctx: ConverterContext,
  node: OxcTSLiteralType,
): RawNode {
  const litNode = node.literal;
  const loc = locOf(node);
  const range = rangeOf(node);

  if (
    litNode.type === 'UnaryExpression' &&
    litNode.argument.type === 'Literal'
  ) {
    const op = litNode.operator === '-' ? '-' : '+';
    const lit = litNode.argument;
    if (typeof lit.bigint === 'string') {
      const bigintStr = `${op}${lit.bigint}`;
      const rawStr = `${op}${lit.raw ?? `${lit.bigint}n`}`;
      let value: bigint | null = null;
      if (typeof BigInt === 'function') {
        try {
          value = BigInt(bigintStr);
        } catch {
          value = null;
        }
      }
      return {
        type: 'BigIntLiteralTypeAnnotation',
        loc,
        value,
        raw: rawStr,
        bigint: bigintStr,
        range,
      };
    }
    if (typeof lit.value === 'number') {
      const value = op === '-' ? -lit.value : lit.value;
      const rawStr = `${op}${lit.raw ?? String(lit.value)}`;
      return {
        type: 'NumberLiteralTypeAnnotation',
        loc,
        value,
        raw: rawStr,
        range,
      };
    }
  }

  if (litNode.type === 'Literal') {
    if (typeof litNode.bigint === 'string') {
      const bigint = litNode.bigint;
      const rawStr = litNode.raw ?? `${bigint}n`;
      let value: bigint | null =
        typeof litNode.value === 'bigint' ? litNode.value : null;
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
        raw: rawStr,
        bigint,
        range,
      };
    }
    if (typeof litNode.value === 'string') {
      return {
        type: 'StringLiteralTypeAnnotation',
        loc,
        value: litNode.value,
        raw: litNode.raw ?? JSON.stringify(litNode.value),
        range,
      };
    }
    if (typeof litNode.value === 'number') {
      return {
        type: 'NumberLiteralTypeAnnotation',
        loc,
        value: litNode.value,
        raw: litNode.raw ?? String(litNode.value),
        range,
      };
    }
    if (typeof litNode.value === 'boolean') {
      return {
        type: 'BooleanLiteralTypeAnnotation',
        loc,
        value: litNode.value,
        raw: litNode.raw ?? (litNode.value ? 'true' : 'false'),
        range,
      };
    }
    if (litNode.value == null) {
      return {
        type: 'NullLiteralTypeAnnotation',
        loc,
        range,
      };
    }
  }

  if (litNode.type === 'TemplateLiteral') {
    return {
      type: 'TemplateLiteralTypeAnnotation',
      loc,
      quasis: litNode.quasis.map(q => ctx.convertNode(q)),
      types: [],
      range,
    };
  }

  return {type: 'AnyTypeAnnotation', loc, range};
}

export function convertTypeNode(ctx: ConverterContext, node: OxcNode): RawNode {
  const loc = locOf(node);
  const range = rangeOf(node);

  switch (node.type) {
    case 'TSAnyKeyword':
    case 'TSJSDocUnknownType':
      return {type: 'AnyTypeAnnotation', loc, range};
    case 'FlowMixedKeyword':
      return {type: 'MixedTypeAnnotation', loc, range};
    case 'TSUnknownKeyword':
      return {type: 'UnknownTypeAnnotation', loc, range};
    case 'FlowEmptyKeyword':
      return {type: 'EmptyTypeAnnotation', loc, range};
    case 'TSNeverKeyword':
      return {type: 'NeverTypeAnnotation', loc, range};
    case 'TSVoidKeyword':
      return {type: 'VoidTypeAnnotation', loc, range};
    case 'TSUndefinedKeyword':
      return {type: 'UndefinedTypeAnnotation', loc, range};
    case 'TSNullKeyword':
      return {type: 'NullLiteralTypeAnnotation', loc, range};
    case 'TSBooleanKeyword':
      return {type: 'BooleanTypeAnnotation', loc, range};
    case 'TSNumberKeyword':
      return {type: 'NumberTypeAnnotation', loc, range};
    case 'TSStringKeyword':
      return {type: 'StringTypeAnnotation', loc, range};
    case 'TSSymbolKeyword':
      return {type: 'SymbolTypeAnnotation', loc, range};
    case 'TSBigIntKeyword':
      return {type: 'BigIntTypeAnnotation', loc, range};
    case 'TSThisType':
      return {type: 'ThisTypeAnnotation', loc, range};
    case 'FlowExistsType':
      return {type: 'ExistsTypeAnnotation', loc, range};
    case 'TSObjectKeyword':
      return {
        type: 'GenericTypeAnnotation',
        loc,
        id: makeIdent('object', loc, range),
        typeArguments: null,
        range,
      };
    case 'TSIntrinsicKeyword':
      return {
        type: 'GenericTypeAnnotation',
        loc,
        id: makeIdent('intrinsic', loc, range),
        typeArguments: null,
        range,
      };
    case 'FlowImplicitTypeArgument':
      return {
        type: 'GenericTypeAnnotation',
        loc,
        id: makeIdent('_', loc, range),
        typeArguments: null,
        range,
      };

    case 'TSParenthesizedType':
    case 'TSJSDocNonNullableType':
      return ctx.convertTypeNode(node.typeAnnotation);

    case 'FlowNullableType':
    case 'TSJSDocNullableType':
      return {
        type: 'NullableTypeAnnotation',
        loc,
        typeAnnotation: ctx.convertTypeNode(node.typeAnnotation),
        range,
      };

    case 'TSUnionType':
      if (node.types.length === 1) {
        return ctx.convertTypeNode(node.types[0]);
      }
      return {
        type: 'UnionTypeAnnotation',
        loc,
        types: node.types.map(t => ctx.convertTypeNode(t)),
        range,
      };

    case 'TSIntersectionType':
      if (node.types.length === 1) {
        return ctx.convertTypeNode(node.types[0]);
      }
      return {
        type: 'IntersectionTypeAnnotation',
        loc,
        types: node.types.map(t => ctx.convertTypeNode(t)),
        range,
      };

    case 'TSArrayType':
      return {
        type: 'ArrayTypeAnnotation',
        loc,
        elementType: ctx.convertTypeNode(node.elementType),
        range,
      };

    case 'TSIndexedAccessType':
      return {
        type: 'IndexedAccessType',
        loc,
        objectType: ctx.convertTypeNode(node.objectType),
        indexType: ctx.convertTypeNode(node.indexType),
        range,
      };

    case 'FlowOptionalIndexedAccessType':
      return {
        type: 'OptionalIndexedAccessType',
        loc,
        objectType: ctx.convertTypeNode(node.objectType),
        indexType: ctx.convertTypeNode(node.indexType),
        optional: node.optional === true,
        range,
      };

    case 'TSTypeOperator': {
      const inner = ctx.convertTypeNode(node.typeAnnotation);
      if (node.operator === 'keyof') {
        return {
          type: 'KeyofTypeAnnotation',
          loc,
          argument: inner,
          range,
        };
      }
      return {
        type: 'TypeOperator',
        loc,
        operator: node.operator,
        typeAnnotation: inner,
        range,
      };
    }

    case 'FlowRendersType':
      return ctx.convertRendersType(node);

    case 'TSLiteralType':
      return convertLiteralType(ctx, node);

    case 'TSTemplateLiteralType':
      return {
        type: 'TemplateLiteralTypeAnnotation',
        loc,
        quasis: node.quasis.map(q => ctx.convertNode(q)),
        types: node.types.map(t => ctx.convertTypeNode(t)),
        range,
      };

    case 'TSTypeReference': {
      const typeName = node.typeName;
      if (
        !ctx.isTsFile &&
        typeName.type === 'Identifier' &&
        node.typeArguments == null
      ) {
        if (typeName.name === 'mixed') {
          return {type: 'MixedTypeAnnotation', loc, range};
        }
        if (typeName.name === 'empty') {
          return {type: 'EmptyTypeAnnotation', loc, range};
        }
        if (typeName.name === 'bool') {
          return {type: 'BooleanTypeAnnotation', loc, range};
        }
      }
      return {
        type: 'GenericTypeAnnotation',
        loc,
        id: ctx.convertTSTypeName(typeName),
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        range,
      };
    }

    case 'TSImportType': {
      const impSpan = importTypeSpan(ctx.sourceText, node);
      const importType: RawNode = {
        type: 'ImportType',
        loc: impSpan.loc,
        source: ctx.convertLiteral(node.source, false),
        range: impSpan.range,
      };
      const id =
        node.qualifier != null
          ? attachImportQualifier(
              ctx,
              node,
              importType,
              node.qualifier,
              'QualifiedTypeIdentifier',
            )
          : importType;
      return {
        type: 'GenericTypeAnnotation',
        loc,
        id,
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        range,
      };
    }

    case 'TSTypeQuery': {
      const exprName = node.exprName;
      const out: RawNode = {
        type: 'TypeofTypeAnnotation',
        loc,
        argument: convertTypeofExprName(ctx, exprName),
        range,
      };
      const targs =
        node.typeArguments ??
        (exprName.type === 'TSImportType' ? exprName.typeArguments : null);
      if (targs != null) {
        out.typeArguments = ctx.convertTypeParameterInstantiation(targs);
      }
      return out;
    }

    case 'TSTupleType':
      return {
        type: 'TupleTypeAnnotation',
        loc,
        elementTypes: node.elementTypes.map(el => ctx.convertTupleElement(el)),
        inexact: ctx.isInexactTuple(node, node.elementTypes),
        range,
      };

    case 'TSConditionalType':
      return {
        type: 'ConditionalTypeAnnotation',
        loc,
        checkType: ctx.convertTypeNode(node.checkType),
        extendsType: ctx.convertTypeNode(node.extendsType),
        trueType: ctx.convertTypeNode(node.trueType),
        falseType: ctx.convertTypeNode(node.falseType),
        range,
      };

    case 'TSInferType':
      return {
        type: 'InferTypeAnnotation',
        loc,
        typeParameter: ctx.convertTypeParameter(node.typeParameter, true),
        range,
      };

    case 'TSTypePredicate': {
      const paramNameNode = node.parameterName;
      const parameterName =
        paramNameNode.type === 'Identifier'
          ? ctx.convertIdentifier(paramNameNode)
          : makeIdent('this', locOf(paramNameNode), rangeOf(paramNameNode));
      const taNode = node.typeAnnotation;
      const typeAnnotation =
        taNode != null ? ctx.convertTypeNode(taNode.typeAnnotation) : null;
      const kind =
        node.asserts === true
          ? 'asserts'
          : node.start < paramNameNode.start &&
              startsWithWord(ctx.sourceText, node.start, 'implies')
            ? 'implies'
            : null;
      return {
        type: 'TypePredicate',
        loc,
        parameterName,
        typeAnnotation,
        kind,
        range,
      };
    }

    case 'TSMappedType':
      return ctx.convertMappedType(node);

    case 'TSTypeLiteral':
      return ctx.convertObjectTypeFromMembers(node.members, node, false, false);

    case 'FlowObjectType':
      return ctx.convertObjectTypeFromMembers(
        node.members,
        node,
        node.exact === true,
        node.inexact === true,
      );

    case 'FlowInterfaceType':
      return {
        type: 'InterfaceTypeAnnotation',
        loc,
        extends: node.extends.map(e => ctx.convertInterfaceExtends(e)),
        body: ctx.convertObjectTypeFromMembers(
          node.body.body,
          node.body,
          false,
          false,
        ),
        range,
      };

    case 'FlowFunctionType':
      return ctx.convertFlowFunctionType(node);

    case 'TSFunctionType':
      return ctx.convertCallableToFunctionType(node);

    case 'TSConstructorType': {
      const fn = ctx.convertCallableToFunctionType(node);
      return {
        type: 'ConstructorTypeAnnotation',
        loc,
        abstract: node.abstract === true,
        params: fn.params,
        returnType: fn.returnType,
        rest: fn.rest,
        typeParameters: fn.typeParameters,
        range,
      };
    }

    case 'FlowComponentType':
      return ctx.convertFlowComponentType(node);

    default:
      return {type: 'AnyTypeAnnotation', loc, range};
  }
}
