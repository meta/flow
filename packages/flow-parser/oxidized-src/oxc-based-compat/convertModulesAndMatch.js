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
  OxcExportAllDeclaration,
  OxcExportDefaultDeclaration,
  OxcExportNamedDeclaration,
  OxcExportNamespaceSpecifier,
  OxcExportSpecifier,
  OxcFlowMatchExpressionCase,
  OxcFlowMatchObjectPattern,
  OxcFlowMatchRestPattern,
  OxcFlowMatchStatementCase,
  OxcFlowOpaqueTypeDeclaration,
  OxcIdentifier,
  OxcImportDeclaration,
  OxcImportSpecifier,
  OxcNode,
  OxcSpan,
  OxcTSEnumBody,
  OxcTSEnumDeclaration,
  OxcTSEnumMember,
  OxcTSImportEqualsDeclaration,
  OxcTSInterfaceDeclaration,
  OxcTSModuleDeclaration,
  OxcTSTypeAliasDeclaration,
} from './OxcAST';
import type {ConverterContext, RawNode} from './converterUtils';

import {
  isAmbientDeclarationNode,
  locOf,
  makeIdent,
  rangeOf,
  skipClosingParensWsComments,
  skipWsAndComments,
  startsWithWord,
  subspanLoc,
} from './converterUtils';

function convertEnumMemberInit(
  ctx: ConverterContext,
  initNode: OxcNode,
  fallbackKind: string | null,
): Readonly<{init: RawNode, kind: string}> {
  if (
    initNode.type === 'UnaryExpression' &&
    (initNode.operator === '-' || initNode.operator === '+') &&
    initNode.argument.type === 'Literal'
  ) {
    const op = initNode.operator;
    const lit = initNode.argument;
    if (typeof lit.value === 'number') {
      const val = op === '-' ? -lit.value : lit.value;
      const rawStr = `${op}${lit.raw ?? String(lit.value)}`;
      return {
        kind: 'number',
        init: {
          type: 'Literal',
          loc: locOf(initNode),
          value: val,
          raw: rawStr,
          literalType: 'numeric',
          range: rangeOf(initNode),
        },
      };
    }
    if (typeof lit.bigint === 'string') {
      const bigintStr = op === '-' ? `-${lit.bigint}` : lit.bigint;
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
        kind: 'bigint',
        init: {
          type: 'Literal',
          loc: locOf(initNode),
          value,
          raw: rawStr,
          literalType: 'bigint',
          bigint: bigintStr,
          range: rangeOf(initNode),
        },
      };
    }
  }

  const converted = ctx.convertNode(initNode);
  if (initNode.type === 'Literal') {
    if (typeof initNode.bigint === 'string') {
      return {kind: 'bigint', init: converted};
    }
    if (typeof initNode.value === 'number') {
      return {kind: 'number', init: converted};
    }
    if (typeof initNode.value === 'boolean') {
      return {kind: 'boolean', init: converted};
    }
    if (typeof initNode.value === 'string') {
      return {kind: 'string', init: converted};
    }
  }
  return {kind: fallbackKind ?? 'string', init: converted};
}

function convertEnumMember(
  ctx: ConverterContext,
  member: OxcTSEnumMember,
  explicitType: string | null,
): RawNode {
  const id = ctx.convertNode(member.id);
  const initNode = member.initializer;
  if (initNode == null) {
    return {
      type: 'EnumDefaultedMember',
      loc: locOf(member),
      id,
      range: rangeOf(member),
    };
  }

  const {init, kind} = convertEnumMemberInit(ctx, initNode, explicitType);
  const memberType =
    kind === 'number'
      ? 'EnumNumberMember'
      : kind === 'boolean'
        ? 'EnumBooleanMember'
        : kind === 'bigint'
          ? 'EnumBigIntMember'
          : 'EnumStringMember';
  return {
    type: memberType,
    loc: locOf(member),
    id,
    init,
    range: rangeOf(member),
  };
}

function convertEnumBody(ctx: ConverterContext, body: OxcTSEnumBody): RawNode {
  const explicitRaw = body.explicitType ?? null;
  const explicitType = explicitRaw === 'bigInt' ? 'bigint' : explicitRaw;
  return {
    type: 'EnumBody',
    loc: locOf(body),
    members: body.members.map(m => convertEnumMember(ctx, m, explicitType)),
    explicitType,
    hasUnknownMembers: body.hasUnknownMembers === true,
    range: rangeOf(body),
  };
}

export function convertEnumDeclaration(
  ctx: ConverterContext,
  node: OxcTSEnumDeclaration,
  forceDeclare: boolean,
): RawNode {
  const isDeclare = forceDeclare || node.declare === true;
  const body = convertEnumBody(ctx, node.body);
  const out: RawNode = {
    type: isDeclare ? 'DeclareEnum' : 'EnumDeclaration',
    loc: locOf(node),
    id: ctx.convertIdentifier(node.id),
    body,
    range: rangeOf(node),
  };
  if (
    forceDeclare ||
    (isDeclare && !startsWithWord(ctx.sourceText, node.start, 'declare'))
  ) {
    out.implicitDeclare = true;
  }
  if (node.const === true) {
    out.const = true;
  }
  return out;
}

export function convertTypeAliasDeclaration(
  ctx: ConverterContext,
  node: OxcTSTypeAliasDeclaration,
  inDeclareExport: boolean,
): RawNode {
  const isDeclare = !inDeclareExport && node.declare === true;
  const out: RawNode = {
    type: isDeclare ? 'DeclareTypeAlias' : 'TypeAlias',
    loc: locOf(node),
    id: ctx.convertIdentifier(node.id),
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    right: ctx.convertTypeNode(node.typeAnnotation),
    range: rangeOf(node),
  };
  if (isDeclare && !startsWithWord(ctx.sourceText, node.start, 'declare')) {
    out.implicitDeclare = true;
  }
  return out;
}

export function convertOpaqueTypeDeclaration(
  ctx: ConverterContext,
  node: OxcFlowOpaqueTypeDeclaration,
  forceDeclare: boolean,
): RawNode {
  const isDeclare = forceDeclare || node.declare === true;
  const out: RawNode = {
    type: isDeclare ? 'DeclareOpaqueType' : 'OpaqueType',
    loc: locOf(node),
    id: ctx.convertIdentifier(node.id),
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    impltype: node.implType != null ? ctx.convertTypeNode(node.implType) : null,
    lowerBound:
      node.lowerBound != null ? ctx.convertTypeNode(node.lowerBound) : null,
    upperBound:
      node.upperBound != null ? ctx.convertTypeNode(node.upperBound) : null,
    supertype:
      node.legacyUpperBound != null
        ? ctx.convertTypeNode(node.legacyUpperBound)
        : null,
    range: rangeOf(node),
  };
  if (
    forceDeclare ||
    (isDeclare && !startsWithWord(ctx.sourceText, node.start, 'declare'))
  ) {
    out.implicitDeclare = true;
  }
  return out;
}

export function convertInterfaceDeclaration(
  ctx: ConverterContext,
  node: OxcTSInterfaceDeclaration,
  inDeclareExport: boolean,
): RawNode {
  const isDeclare = !inDeclareExport && node.declare === true;
  const out: RawNode = {
    type: isDeclare ? 'DeclareInterface' : 'InterfaceDeclaration',
    loc: locOf(node),
    id: ctx.convertIdentifier(node.id),
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    extends: node.extends.map(e => ctx.convertInterfaceExtends(e)),
    body: ctx.convertObjectTypeFromMembers(
      node.body.body,
      node.body,
      false,
      false,
    ),
    range: rangeOf(node),
  };
  if (isDeclare && !startsWithWord(ctx.sourceText, node.start, 'declare')) {
    out.implicitDeclare = true;
  }
  return out;
}

function flattenModuleId(id: OxcNode): Array<OxcIdentifier> {
  if (id.type === 'TSQualifiedName') {
    return [...flattenModuleId(id.left), id.right];
  }
  if (id.type === 'Identifier') {
    return [id];
  }
  return [];
}

export function convertModuleDeclaration(
  ctx: ConverterContext,
  node: OxcTSModuleDeclaration,
  inDeclareExport: boolean = false,
): RawNode {
  const bodyNode = node.body;
  const bodyStmts =
    bodyNode != null ? ctx.convertStatementList(bodyNode.body) : [];
  const emptyLoc = {
    source: node.loc.source,
    start: node.loc.end,
    end: node.loc.end,
  };
  const bodyBlock: RawNode = {
    type: 'BlockStatement',
    loc: bodyNode != null ? locOf(bodyNode) : emptyLoc,
    body: bodyStmts,
    range: bodyNode != null ? rangeOf(bodyNode) : [node.end, node.end],
  };

  const isGlobal = node.global === true || node.kind === 'global';
  if (isGlobal) {
    const out: RawNode = {
      type: 'DeclareNamespace',
      loc: locOf(node),
      global: true,
      id:
        node.id.type === 'Identifier'
          ? ctx.convertIdentifier(node.id)
          : makeIdent('global', locOf(node.id), rangeOf(node.id)),
      body: bodyBlock,
      keyword: 'namespace',
      range: rangeOf(node),
    };
    if (
      !inDeclareExport &&
      !startsWithWord(ctx.sourceText, node.start, 'declare')
    ) {
      out.implicitDeclare = true;
    }
    return out;
  }

  if (
    node.kind === 'module' &&
    (node.id.type === 'Literal' || (!ctx.isTsFile && node.declare === true))
  ) {
    return {
      type: 'DeclareModule',
      loc: locOf(node),
      id: ctx.convertNode(node.id),
      body: bodyBlock,
      range: rangeOf(node),
    };
  }

  const segments = flattenModuleId(node.id);
  const keyword = node.kind === 'module' ? 'module' : 'namespace';
  const isImplicit =
    !inDeclareExport && !startsWithWord(ctx.sourceText, node.start, 'declare');
  let currentBody = bodyBlock;
  for (let i = segments.length - 1; i >= 1; i--) {
    const seg = segments[i];
    const innerNs: RawNode = {
      type: 'DeclareNamespace',
      loc: locOf(node),
      global: false,
      id: ctx.convertIdentifier(seg),
      body: currentBody,
      keyword,
      implicitDeclare: true,
      range: rangeOf(node),
    };
    currentBody = {
      type: 'BlockStatement',
      loc: locOf(node),
      body: [innerNs],
      range: rangeOf(node),
    };
  }

  const firstSeg = segments[0];
  const out: RawNode = {
    type: 'DeclareNamespace',
    loc: locOf(node),
    global: false,
    id:
      firstSeg != null
        ? ctx.convertIdentifier(firstSeg)
        : makeIdent('_', locOf(node.id), rangeOf(node.id)),
    body: currentBody,
    keyword,
    range: rangeOf(node),
  };
  if (isImplicit) {
    out.implicitDeclare = true;
  }
  return out;
}

export function convertImportSpecifier(
  ctx: ConverterContext,
  node: OxcImportSpecifier,
  parentImportKind: string,
): RawNode {
  const specKind =
    parentImportKind !== 'value'
      ? null
      : node.importKind === 'type' || node.importKind === 'typeof'
        ? node.importKind
        : null;
  return {
    type: 'ImportSpecifier',
    loc: locOf(node),
    imported: ctx.convertNode(node.imported),
    local: ctx.convertIdentifier(node.local),
    importKind: specKind,
    range: rangeOf(node),
  };
}

export function convertImportDeclaration(
  ctx: ConverterContext,
  node: OxcImportDeclaration,
): RawNode {
  const importKind = node.importKind ?? 'value';
  const specifiers = node.specifiers.map(s =>
    s.type === 'ImportSpecifier'
      ? convertImportSpecifier(ctx, s, importKind)
      : ctx.convertNode(s),
  );
  return {
    type: 'ImportDeclaration',
    loc: locOf(node),
    specifiers,
    source: ctx.convertLiteral(node.source, false),
    importKind,
    attributes: node.attributes.map(a => ctx.convertNode(a)),
    phase: node.phase ?? null,
    range: rangeOf(node),
  };
}

export function convertImportEqualsDeclaration(
  ctx: ConverterContext,
  node: OxcTSImportEqualsDeclaration,
  isExport: boolean,
  outerSpan: OxcSpan = node,
): RawNode {
  const modRef = node.moduleReference;
  const convertedRef =
    modRef.type === 'TSQualifiedName'
      ? ctx.convertTSTypeName(modRef)
      : ctx.convertNode(modRef);
  return {
    type: 'ImportEqualsDeclaration',
    loc: locOf(outerSpan),
    id: ctx.convertIdentifier(node.id),
    moduleReference: convertedRef,
    importKind: node.importKind,
    isExport,
    range: rangeOf(outerSpan),
  };
}

export function convertExportSpecifier(
  ctx: ConverterContext,
  node: OxcExportSpecifier | OxcExportNamespaceSpecifier,
): RawNode {
  if (node.type === 'ExportNamespaceSpecifier') {
    return {
      type: 'ExportNamespaceSpecifier',
      loc: locOf(node),
      exported: ctx.convertNode(node.exported),
      range: rangeOf(node),
    };
  }
  return {
    type: 'ExportSpecifier',
    loc: locOf(node),
    exported: ctx.convertNode(node.exported),
    local: ctx.convertNode(node.local),
    exportKind: node.exportKind ?? 'value',
    range: rangeOf(node),
  };
}

function convertDeclarationInsideDeclareExport(
  ctx: ConverterContext,
  decl: OxcNode,
  inExplicitDeclareExport: boolean,
): RawNode {
  switch (decl.type) {
    case 'TSTypeAliasDeclaration':
      return convertTypeAliasDeclaration(ctx, decl, true);
    case 'TSInterfaceDeclaration':
      return convertInterfaceDeclaration(ctx, decl, true);
    case 'FlowOpaqueTypeDeclaration':
      return convertOpaqueTypeDeclaration(ctx, decl, true);
    case 'VariableDeclaration':
      return ctx.convertVariableDeclaration(decl, true);
    case 'ClassDeclaration':
      return ctx.convertClass(decl, true);
    case 'FlowDeclareClass':
      return ctx.convertFlowDeclareClass(decl, true);
    case 'TSEnumDeclaration':
      return convertEnumDeclaration(ctx, decl, true);
    case 'FlowComponentDeclaration':
      return ctx.convertFlowComponentDeclaration(decl, true);
    case 'TSModuleDeclaration':
      return convertModuleDeclaration(ctx, decl, true);
    case 'TSDeclareFunction':
      return ctx.convertTSDeclareFunction(decl, inExplicitDeclareExport);
    case 'FlowDeclareFunction':
      return ctx.convertFlowDeclareFunction(decl, inExplicitDeclareExport);
    case 'FlowHookDeclaration':
      return ctx.convertFlowHookDeclaration(decl, inExplicitDeclareExport);
    case 'TSTypeAnnotation':
      return ctx.convertTypeNode(decl.typeAnnotation);
    default:
      return ctx.convertNode(decl);
  }
}

export function convertExportNamedDeclaration(
  ctx: ConverterContext,
  node: OxcExportNamedDeclaration,
): RawNode {
  const decl = node.declaration;
  if (decl != null && decl.type === 'TSImportEqualsDeclaration') {
    return convertImportEqualsDeclaration(ctx, decl, true, node);
  }

  const explicitDeclare = startsWithWord(ctx.sourceText, node.start, 'declare');
  const ambientDecl =
    decl != null &&
    (isAmbientDeclarationNode(decl) ||
      (ctx.inAmbient &&
        ((decl.type === 'VariableDeclaration' &&
          decl.declarations.every(d => d.init == null)) ||
          decl.type === 'ClassDeclaration' ||
          decl.type === 'FlowComponentDeclaration' ||
          decl.type === 'FlowHookDeclaration' ||
          decl.type === 'TSModuleDeclaration')));

  if (explicitDeclare || ambientDecl) {
    const convertedDecl =
      decl != null
        ? convertDeclarationInsideDeclareExport(ctx, decl, explicitDeclare)
        : null;
    const out: RawNode = {
      type: 'DeclareExportDeclaration',
      loc: locOf(node),
      default: false,
      declaration: convertedDecl,
      specifiers: node.specifiers.map(s => convertExportSpecifier(ctx, s)),
      source:
        node.source != null ? ctx.convertLiteral(node.source, false) : null,
      range: rangeOf(node),
    };
    if (!explicitDeclare) {
      out.implicitDeclare = true;
    }
    return out;
  }

  const convertedDecl = decl != null ? ctx.convertNode(decl) : null;
  let exportKind = node.exportKind ?? 'value';
  if (
    decl != null &&
    (decl.type === 'TSTypeAliasDeclaration' ||
      decl.type === 'TSInterfaceDeclaration' ||
      decl.type === 'FlowOpaqueTypeDeclaration')
  ) {
    exportKind = 'type';
  }
  const attributes = node.attributes.map(a => ctx.convertNode(a));
  const out: RawNode = {
    type: 'ExportNamedDeclaration',
    loc: locOf(node),
    declaration: convertedDecl,
    specifiers: node.specifiers.map(s => convertExportSpecifier(ctx, s)),
    source: node.source != null ? ctx.convertLiteral(node.source, false) : null,
    exportKind,
    phase: node.phase ?? null,
    range: rangeOf(node),
  };
  if (attributes.length > 0) {
    out.attributes = attributes;
  }
  return out;
}

export function convertExportDefaultDeclaration(
  ctx: ConverterContext,
  node: OxcExportDefaultDeclaration,
): RawNode {
  const decl = node.declaration;
  const explicitDeclare = startsWithWord(ctx.sourceText, node.start, 'declare');
  const ambientDecl =
    isAmbientDeclarationNode(decl) ||
    (ctx.inAmbient &&
      (decl.type === 'FlowComponentDeclaration' ||
        decl.type === 'FlowHookDeclaration'));

  if (explicitDeclare || ambientDecl) {
    const convertedDecl = convertDeclarationInsideDeclareExport(
      ctx,
      decl,
      explicitDeclare,
    );
    const out: RawNode = {
      type: 'DeclareExportDeclaration',
      loc: locOf(node),
      default: true,
      declaration: convertedDecl,
      specifiers: [],
      source: null,
      range: rangeOf(node),
    };
    if (!explicitDeclare) {
      out.implicitDeclare = true;
    }
    return out;
  }

  const convertedDecl =
    decl.type === 'ClassDeclaration'
      ? ctx.convertClass(decl, false, false)
      : ctx.convertNode(decl);
  const exportKind =
    node.exportKind === 'type' || decl.type === 'TSInterfaceDeclaration'
      ? 'type'
      : 'value';
  return {
    type: 'ExportDefaultDeclaration',
    loc: locOf(node),
    declaration: convertedDecl,
    exportKind,
    range: rangeOf(node),
  };
}

export function convertExportAllDeclaration(
  ctx: ConverterContext,
  node: OxcExportAllDeclaration,
): RawNode {
  const source = ctx.convertLiteral(node.source, false);
  const explicitDeclare = startsWithWord(ctx.sourceText, node.start, 'declare');
  const isDeclare = explicitDeclare || node.declare === true;
  const expNode = node.exported;

  if (isDeclare) {
    if (expNode != null) {
      let pos = node.start;
      if (startsWithWord(ctx.sourceText, pos, 'declare')) {
        pos = skipWsAndComments(ctx.sourceText, pos + 7, expNode.start);
      }
      if (startsWithWord(ctx.sourceText, pos, 'export')) {
        pos = skipWsAndComments(ctx.sourceText, pos + 6, expNode.start);
      }
      if (startsWithWord(ctx.sourceText, pos, 'type')) {
        pos = skipWsAndComments(ctx.sourceText, pos + 4, expNode.start);
      }
      const hasStar =
        pos < expNode.start && ctx.sourceText.charCodeAt(pos) === 42;
      const starIdx = pos;
      const nsLoc = hasStar
        ? subspanLoc(ctx.sourceText, node, starIdx, starIdx + 1)
        : locOf(expNode);
      const nsRange: Range = hasStar
        ? [starIdx, starIdx + 1]
        : rangeOf(expNode);
      const nsSpec: RawNode = {
        type: 'ExportNamespaceSpecifier',
        loc: nsLoc,
        exported: ctx.convertNode(expNode),
        range: nsRange,
      };
      const out: RawNode = {
        type: 'DeclareExportDeclaration',
        loc: locOf(node),
        default: false,
        declaration: null,
        specifiers: [nsSpec],
        source,
        range: rangeOf(node),
      };
      if (!explicitDeclare) {
        out.implicitDeclare = true;
      }
      return out;
    }
    const out: RawNode = {
      type: 'DeclareExportAllDeclaration',
      loc: locOf(node),
      source,
      range: rangeOf(node),
    };
    if (!explicitDeclare) {
      out.implicitDeclare = true;
    }
    return out;
  }

  const attributes = node.attributes.map(a => ctx.convertNode(a));
  const out: RawNode = {
    type: 'ExportAllDeclaration',
    loc: locOf(node),
    source,
    exported: expNode != null ? ctx.convertNode(expNode) : null,
    exportKind: node.exportKind ?? 'value',
    phase: node.phase ?? null,
    range: rangeOf(node),
  };
  if (attributes.length > 0) {
    out.attributes = attributes;
  }
  return out;
}

function convertMatchRestPattern(
  ctx: ConverterContext,
  node: OxcFlowMatchRestPattern,
): RawNode {
  const arg = node.argument;
  return {
    type: 'MatchRestPattern',
    loc: locOf(node),
    argument: arg != null ? convertMatchPattern(ctx, arg) : null,
    range: rangeOf(node),
  };
}

function convertMatchObjectPattern(
  ctx: ConverterContext,
  node: OxcFlowMatchObjectPattern,
  targetType: 'MatchObjectPattern' | 'MatchInstanceObjectPattern',
): RawNode {
  const properties = node.properties.map(p => ({
    type: 'MatchObjectPatternProperty',
    loc: locOf(p),
    key: ctx.convertNode(p.key),
    pattern: convertMatchPattern(ctx, p.pattern),
    shorthand: p.shorthand === true,
    range: rangeOf(p),
  }));
  const restNode = node.rest;
  return {
    type: targetType,
    loc: locOf(node),
    properties,
    rest: restNode != null ? convertMatchRestPattern(ctx, restNode) : null,
    range: rangeOf(node),
  };
}

export function convertMatchPattern(
  ctx: ConverterContext,
  node: OxcNode,
): RawNode {
  switch (node.type) {
    case 'FlowMatchWildcardPattern':
      return {
        type: 'MatchWildcardPattern',
        loc: locOf(node),
        range: rangeOf(node),
      };

    case 'Literal':
      return {
        type: 'MatchLiteralPattern',
        loc: locOf(node),
        literal: ctx.convertLiteral(node, false),
        range: rangeOf(node),
      };

    case 'UnaryExpression':
      return {
        type: 'MatchUnaryPattern',
        loc: locOf(node),
        operator: node.operator,
        argument:
          node.argument.type === 'Literal'
            ? ctx.convertLiteral(node.argument, false)
            : ctx.convertNode(node.argument),
        range: rangeOf(node),
      };

    case 'Identifier':
      return {
        type: 'MatchIdentifierPattern',
        loc: locOf(node),
        id: ctx.convertIdentifier(node),
        range: rangeOf(node),
      };

    case 'MemberExpression':
      return {
        type: 'MatchMemberPattern',
        loc: locOf(node),
        base: convertMatchPattern(ctx, node.object),
        property: ctx.convertNode(node.property),
        range: rangeOf(node),
      };

    case 'FlowMatchBindingPattern':
      return {
        type: 'MatchBindingPattern',
        loc: locOf(node),
        id: ctx.convertIdentifier(node.id),
        kind: node.kind,
        range: rangeOf(node),
      };

    case 'FlowMatchObjectPattern':
      return convertMatchObjectPattern(ctx, node, 'MatchObjectPattern');

    case 'FlowMatchInstancePattern':
      return {
        type: 'MatchInstancePattern',
        loc: locOf(node),
        targetConstructor: convertMatchPattern(ctx, node.constructor),
        properties: convertMatchObjectPattern(
          ctx,
          node.properties,
          'MatchInstanceObjectPattern',
        ),
        range: rangeOf(node),
      };

    case 'FlowMatchArrayPattern':
      return {
        type: 'MatchArrayPattern',
        loc: locOf(node),
        elements: node.elements.map(el => convertMatchPattern(ctx, el)),
        rest:
          node.rest != null ? convertMatchRestPattern(ctx, node.rest) : null,
        range: rangeOf(node),
      };

    case 'FlowMatchOrPattern':
      return {
        type: 'MatchOrPattern',
        loc: locOf(node),
        patterns: node.patterns.map(p => convertMatchPattern(ctx, p)),
        range: rangeOf(node),
      };

    case 'FlowMatchAsPattern': {
      const idNode = node.id;
      const convertedId = ctx.convertIdentifier(idNode);
      const matchKind = node.kind;
      let target: RawNode = convertedId;
      if (matchKind != null) {
        let kindStart = idNode.start;
        const afterPat = skipClosingParensWsComments(
          ctx.sourceText,
          node.pattern.end,
          idNode.start,
        );
        if (startsWithWord(ctx.sourceText, afterPat, 'as')) {
          const afterAs = skipWsAndComments(
            ctx.sourceText,
            afterPat + 2,
            idNode.start,
          );
          if (startsWithWord(ctx.sourceText, afterAs, matchKind)) {
            kindStart = afterAs;
          }
        }
        target = {
          type: 'MatchBindingPattern',
          loc: subspanLoc(ctx.sourceText, node, kindStart, idNode.end),
          id: convertedId,
          kind: matchKind,
          range: [kindStart, idNode.end],
        };
      }
      return {
        type: 'MatchAsPattern',
        loc: locOf(node),
        pattern: convertMatchPattern(ctx, node.pattern),
        target,
        range: rangeOf(node),
      };
    }

    default:
      return ctx.convertNode(node);
  }
}

export function convertMatchCase(
  ctx: ConverterContext,
  node: OxcFlowMatchExpressionCase | OxcFlowMatchStatementCase,
  caseType: 'MatchExpressionCase' | 'MatchStatementCase',
): RawNode {
  return {
    type: caseType,
    loc: locOf(node),
    pattern: convertMatchPattern(ctx, node.pattern),
    body: ctx.convertNode(node.body),
    guard: node.guard != null ? ctx.convertNode(node.guard) : null,
    range: rangeOf(node),
  };
}
