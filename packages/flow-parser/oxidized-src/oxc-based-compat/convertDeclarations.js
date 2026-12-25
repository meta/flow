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
  OxcClassBase,
  OxcClassBody,
  OxcFlowComponentDeclaration,
  OxcFlowComponentParameter,
  OxcFlowComponentRestParameter,
  OxcFlowDeclareClass,
  OxcFlowDeclareClassExtendsCall,
  OxcFlowDeclareFunction,
  OxcFunctionLike,
  OxcNode,
  OxcTSInterfaceHeritage,
  OxcTSParameterProperty,
  OxcTSTypeParameterInstantiation,
  OxcVariableDeclaration,
  OxcVariableDeclarator,
} from './OxcAST';
import type {ConverterContext, RawNode} from './converterUtils';

import {
  attachTypeAndOptional,
  identNameSpan,
  locOf,
  makeIdent,
  rangeOf,
  skipWsAndComments,
  startsWithWord,
  subspanLoc,
  trimTrailingMemberSeparator,
} from './converterUtils';

export function convertVariableDeclarator(
  ctx: ConverterContext,
  node: OxcVariableDeclarator,
): RawNode {
  const out: RawNode = {
    type: 'VariableDeclarator',
    loc: locOf(node),
    init: node.init != null ? ctx.convertNode(node.init) : null,
    id: ctx.convertNode(node.id),
    range: rangeOf(node),
  };
  if (node.definite === true) {
    out.definite = true;
  }
  return out;
}

export function convertVariableDeclaration(
  ctx: ConverterContext,
  node: OxcVariableDeclaration,
  inDeclareExport: boolean,
): RawNode {
  const declarations = node.declarations.map(d =>
    convertVariableDeclarator(ctx, d),
  );
  const isImplicitAmbient =
    ctx.inAmbient && node.declarations.every(d => d.init == null);
  if (inDeclareExport || node.declare === true || isImplicitAmbient) {
    const out: RawNode = {
      type: 'DeclareVariable',
      loc: locOf(node),
      declarations,
      kind: node.kind,
      range: rangeOf(node),
    };
    if (
      inDeclareExport ||
      !startsWithWord(ctx.sourceText, node.start, 'declare')
    ) {
      out.implicitDeclare = true;
    }
    return out;
  }
  return {
    type: 'VariableDeclaration',
    loc: locOf(node),
    kind: node.kind,
    declarations,
    range: rangeOf(node),
  };
}

export function convertTSDeclareFunction(
  ctx: ConverterContext,
  node: OxcFunctionLike,
  inDeclareExport: boolean,
): RawNode {
  const fnType = ctx.convertCallableToFunctionType(node);
  const idNode = node.id;
  const trimmed = trimTrailingMemberSeparator(ctx.sourceText, node);
  const trimmedEnd = trimmed.range[1];
  let sigStart = node.start;
  if (node.typeParameters != null) {
    sigStart = node.typeParameters.start;
  } else if (idNode != null) {
    sigStart = skipWsAndComments(ctx.sourceText, idNode.end, trimmedEnd);
  } else {
    const openParen = ctx.sourceText.indexOf('(', node.start);
    if (openParen >= node.start && openParen < trimmedEnd) {
      sigStart = openParen;
    }
  }
  const sigLoc = subspanLoc(ctx.sourceText, node, sigStart, trimmedEnd);
  const sigRange: Range = [sigStart, trimmedEnd];
  fnType.loc = sigLoc;
  fnType.range = sigRange;
  const wrappedType: RawNode = {
    type: 'TypeAnnotation',
    loc: sigLoc,
    typeAnnotation: fnType,
    range: sigRange,
  };
  const out: RawNode = {
    type: 'DeclareFunction',
    loc: locOf(node),
    id:
      idNode != null
        ? makeIdent(
            idNode.name,
            subspanLoc(ctx.sourceText, node, idNode.start, trimmedEnd),
            [idNode.start, trimmedEnd],
            wrappedType,
            false,
          )
        : null,
    predicate: null,
    range: rangeOf(node),
  };
  if (idNode == null) {
    out.typeAnnotation = wrappedType;
  }
  if (
    !inDeclareExport &&
    !startsWithWord(ctx.sourceText, node.start, 'declare')
  ) {
    out.implicitDeclare = true;
  }
  return out;
}

export function convertFunction(
  ctx: ConverterContext,
  node: OxcFunctionLike,
): RawNode {
  if (
    node.type === 'FunctionDeclaration' &&
    (node.declare === true || node.body == null)
  ) {
    return convertTSDeclareFunction(ctx, node, false);
  }

  const params = node.params.map(p => ctx.convertNode(p));
  const typeParameters =
    node.typeParameters != null
      ? ctx.convertTypeParameterDeclaration(node.typeParameters)
      : null;
  const returnType =
    node.returnType != null ? ctx.convertTypeAnnotation(node.returnType) : null;

  if (node.type === 'ArrowFunctionExpression') {
    return {
      type: 'ArrowFunctionExpression',
      loc: locOf(node),
      params,
      body: ctx.convertNode(node.body),
      typeParameters,
      returnType,
      generator: false,
      async: node.async === true,
      id: null,
      predicate: null,
      expression: node.expression === true,
      range: rangeOf(node),
    };
  }

  const idNode = node.id;
  const bodyNode = node.body;
  return {
    type: node.type,
    loc: locOf(node),
    id: idNode != null ? ctx.convertIdentifier(idNode) : null,
    params,
    body: bodyNode != null ? ctx.convertNode(bodyNode) : null,
    typeParameters,
    returnType,
    generator: node.generator === true,
    async: node.async === true,
    predicate: null,
    expression: false,
    range: rangeOf(node),
  };
}

export function convertFlowDeclareFunction(
  ctx: ConverterContext,
  node: OxcFlowDeclareFunction,
  inDeclareExport: boolean,
): RawNode {
  const idNode = node.id;
  const fnTypeNode = node.typeAnnotation;
  const isHook = fnTypeNode.hook === true;
  const convertedType = ctx.convertFlowFunctionType(fnTypeNode);
  const wrappedType: RawNode = {
    type: 'TypeAnnotation',
    loc: locOf(fnTypeNode),
    typeAnnotation: convertedType,
    range: rangeOf(fnTypeNode),
  };
  const idWithAnnot = makeIdent(
    idNode.name,
    {
      source: idNode.loc.source,
      start: idNode.loc.start,
      end: fnTypeNode.loc.end,
    },
    [idNode.start, fnTypeNode.end],
    wrappedType,
    false,
  );
  const isImplicit =
    !inDeclareExport && !startsWithWord(ctx.sourceText, node.start, 'declare');

  if (isHook) {
    const out: RawNode = {
      type: 'DeclareHook',
      loc: locOf(node),
      id: idWithAnnot,
      range: rangeOf(node),
    };
    if (isImplicit) {
      out.implicitDeclare = true;
    }
    return out;
  }

  const out: RawNode = {
    type: 'DeclareFunction',
    loc: locOf(node),
    id: idWithAnnot,
    predicate: null,
    range: rangeOf(node),
  };
  if (isImplicit) {
    out.implicitDeclare = true;
  }
  return out;
}

export function convertFlowHookDeclaration(
  ctx: ConverterContext,
  node: OxcFunctionLike,
  inExplicitDeclareExport: boolean,
): RawNode {
  const bodyNode = node.body;
  if (
    bodyNode == null ||
    (node.type !== 'ArrowFunctionExpression' && node.declare === true)
  ) {
    const hookType = ctx.convertCallableToHookType(node);
    const idNode = node.id;
    const trimmed = trimTrailingMemberSeparator(ctx.sourceText, node);
    const trimmedEnd = trimmed.range[1];
    let sigStart = node.start;
    if (node.typeParameters != null) {
      sigStart = node.typeParameters.start;
    } else if (idNode != null) {
      sigStart = skipWsAndComments(ctx.sourceText, idNode.end, trimmedEnd);
    } else {
      let pos = node.start;
      if (startsWithWord(ctx.sourceText, pos, 'declare')) {
        pos = skipWsAndComments(ctx.sourceText, pos + 7, trimmedEnd);
      }
      if (startsWithWord(ctx.sourceText, pos, 'hook')) {
        pos = skipWsAndComments(ctx.sourceText, pos + 4, trimmedEnd);
      }
      sigStart = pos;
    }
    const sigLoc = subspanLoc(ctx.sourceText, node, sigStart, trimmedEnd);
    const sigRange: Range = [sigStart, trimmedEnd];
    hookType.loc = sigLoc;
    hookType.range = sigRange;
    const wrappedType: RawNode = {
      type: 'TypeAnnotation',
      loc: sigLoc,
      typeAnnotation: hookType,
      range: sigRange,
    };
    const idWithAnnot =
      idNode != null
        ? makeIdent(
            idNode.name,
            subspanLoc(ctx.sourceText, node, idNode.start, trimmedEnd),
            [idNode.start, trimmedEnd],
            wrappedType,
            false,
          )
        : makeIdent('_', sigLoc, sigRange, wrappedType, false);
    const out: RawNode = {
      type: 'DeclareHook',
      loc: locOf(node),
      id: idWithAnnot,
      range: rangeOf(node),
    };
    if (
      !inExplicitDeclareExport &&
      !startsWithWord(ctx.sourceText, node.start, 'declare')
    ) {
      out.implicitDeclare = true;
    }
    return out;
  }

  const idNode = node.id;
  return {
    type: 'HookDeclaration',
    loc: locOf(node),
    id:
      idNode != null
        ? ctx.convertIdentifier(idNode)
        : makeIdent('_', locOf(node), rangeOf(node)),
    params: node.params.map(p => ctx.convertNode(p)),
    body: ctx.convertNode(bodyNode),
    returnType:
      node.returnType != null
        ? ctx.convertTypeAnnotation(node.returnType)
        : null,
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    async: node.async === true,
    range: rangeOf(node),
  };
}

function convertComponentParam(
  ctx: ConverterContext,
  param: OxcFlowComponentParameter,
): RawNode {
  const nameNode =
    param.name.type === 'Literal'
      ? ctx.convertLiteral(param.name, false)
      : ctx.convertIdentifier(param.name);
  const localBase = ctx.convertNode(param.local);
  attachTypeAndOptional(
    ctx,
    localBase,
    param.local,
    param,
    param.typeAnnotation,
    param.optional,
  );
  const initNode = param.initializer;
  const local: RawNode =
    initNode != null
      ? {
          type: 'AssignmentPattern',
          loc: {
            source: param.local.loc.source,
            start: param.local.loc.start,
            end: initNode.loc.end,
          },
          left: localBase,
          right: ctx.convertNode(initNode),
          range: [param.local.start, initNode.end],
        }
      : localBase;
  return {
    type: 'ComponentParameter',
    loc: locOf(param),
    name: nameNode,
    local,
    shorthand: param.shorthand === true,
    range: rangeOf(param),
  };
}

function convertComponentRestParam(
  ctx: ConverterContext,
  rest: OxcFlowComponentRestParameter,
): RawNode {
  const arg = ctx.convertNode(rest.argument);
  attachTypeAndOptional(
    ctx,
    arg,
    rest.argument,
    rest,
    rest.typeAnnotation,
    rest.optional,
  );
  return {
    type: 'RestElement',
    loc: locOf(rest),
    argument: arg,
    range: rangeOf(rest),
  };
}

export function convertFlowComponentDeclaration(
  ctx: ConverterContext,
  node: OxcFlowComponentDeclaration,
  forceDeclare: boolean,
): RawNode {
  const params: Array<RawNode> = node.params.items.map(p =>
    convertComponentParam(ctx, p),
  );
  const restParam = node.params.rest;
  if (restParam != null) {
    params.push(convertComponentRestParam(ctx, restParam));
  }
  const rendersType =
    node.renders != null ? ctx.convertRendersType(node.renders) : null;
  const typeParameters =
    node.typeParameters != null
      ? ctx.convertTypeParameterDeclaration(node.typeParameters)
      : null;
  const bodyNode = node.body;

  if (forceDeclare || node.declare === true || bodyNode == null) {
    const out: RawNode = {
      type: 'DeclareComponent',
      loc: locOf(node),
      id: ctx.convertIdentifier(node.id),
      params,
      rest: null,
      rendersType,
      typeParameters,
      range: rangeOf(node),
    };
    if (
      forceDeclare ||
      !startsWithWord(ctx.sourceText, node.start, 'declare')
    ) {
      out.implicitDeclare = true;
    }
    return out;
  }

  return {
    type: 'ComponentDeclaration',
    loc: locOf(node),
    body: ctx.convertNode(bodyNode),
    id: ctx.convertIdentifier(node.id),
    params,
    rendersType,
    typeParameters,
    async: node.async === true,
    range: rangeOf(node),
  };
}

function convertSuperClassToDeclareExtends(
  ctx: ConverterContext,
  expr: OxcNode,
  superTypeArguments: ?OxcTSTypeParameterInstantiation,
): RawNode {
  if (expr.type === 'CallExpression') {
    const calleeId = ctx.convertExprToTypeIdentifier(expr.callee);
    const calleeTypeArgs =
      expr.typeArguments != null
        ? ctx.convertTypeParameterInstantiation(expr.typeArguments)
        : null;
    const calleeEnd =
      expr.typeArguments != null ? expr.typeArguments.end : expr.callee.end;
    const calleeLoc =
      expr.typeArguments != null
        ? {
            source: expr.callee.loc.source,
            start: expr.callee.loc.start,
            end: expr.typeArguments.loc.end,
          }
        : locOf(expr.callee);
    const callee: RawNode = {
      type: 'GenericTypeAnnotation',
      loc: calleeLoc,
      id: calleeId,
      typeArguments: calleeTypeArgs,
      range: [expr.callee.start, calleeEnd],
    };
    const firstArg = expr.arguments[0];
    const argument =
      firstArg != null
        ? convertSuperClassToDeclareExtends(ctx, firstArg, null)
        : {
            type: 'InterfaceExtends',
            loc: locOf(expr),
            id: makeIdent('_', locOf(expr), rangeOf(expr)),
            typeArguments: null,
            range: rangeOf(expr),
          };
    return {
      type: 'DeclareClassExtendsCall',
      loc: locOf(expr),
      callee,
      argument,
      range: rangeOf(expr),
    };
  }

  if (expr.type === 'TSInstantiationExpression') {
    return {
      type: 'InterfaceExtends',
      loc: locOf(expr),
      id: ctx.convertExprToTypeIdentifier(expr.expression),
      typeArguments: ctx.convertTypeParameterInstantiation(expr.typeArguments),
      range: rangeOf(expr),
    };
  }

  const extLoc =
    superTypeArguments != null
      ? {
          source: expr.loc.source,
          start: expr.loc.start,
          end: superTypeArguments.loc.end,
        }
      : locOf(expr);
  const extRange: Range =
    superTypeArguments != null
      ? [expr.start, superTypeArguments.end]
      : rangeOf(expr);
  return {
    type: 'InterfaceExtends',
    loc: extLoc,
    id: ctx.convertExprToTypeIdentifier(expr),
    typeArguments:
      superTypeArguments != null
        ? ctx.convertTypeParameterInstantiation(superTypeArguments)
        : null,
    range: extRange,
  };
}

function convertAmbientClassToDeclareClass(
  ctx: ConverterContext,
  node: OxcClassBase,
  inDeclareExport: boolean,
): RawNode {
  const extList: Array<RawNode> = [];
  const superClass = node.superClass;
  if (superClass != null) {
    extList.push(
      convertSuperClassToDeclareExtends(
        ctx,
        superClass,
        node.superTypeArguments,
      ),
    );
  }
  const idNode = node.id;
  const out: RawNode = {
    type: 'DeclareClass',
    loc: locOf(node),
    id:
      idNode != null
        ? ctx.convertIdentifier(idNode)
        : makeIdent('_', locOf(node), rangeOf(node)),
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    extends: extList,
    implements: (node.implements ?? []).map(impl =>
      ctx.convertClassImplements(impl),
    ),
    mixins: [],
    body: ctx.convertObjectTypeFromMembers(
      node.body.body,
      node.body,
      false,
      false,
    ),
    range: rangeOf(node),
  };
  if (
    inDeclareExport ||
    !startsWithWord(ctx.sourceText, node.start, 'declare')
  ) {
    out.implicitDeclare = true;
  }
  if (node.abstract === true) {
    out.abstract = true;
  }
  return out;
}

function convertDeclareClassExtends(
  ctx: ConverterContext,
  node: OxcTSInterfaceHeritage | OxcFlowDeclareClassExtendsCall,
): RawNode {
  if (node.type === 'FlowDeclareClassExtendsCall') {
    const calleeEnd =
      node.typeArguments != null ? node.typeArguments.end : node.callee.end;
    const calleeLoc =
      node.typeArguments != null
        ? {
            source: node.callee.loc.source,
            start: node.callee.loc.start,
            end: node.typeArguments.loc.end,
          }
        : locOf(node.callee);
    return {
      type: 'DeclareClassExtendsCall',
      loc: locOf(node),
      callee: {
        type: 'GenericTypeAnnotation',
        loc: calleeLoc,
        id: ctx.convertTSTypeName(node.callee),
        typeArguments:
          node.typeArguments != null
            ? ctx.convertTypeParameterInstantiation(node.typeArguments)
            : null,
        range: [node.callee.start, calleeEnd],
      },
      argument: convertDeclareClassExtends(ctx, node.argument),
      range: rangeOf(node),
    };
  }
  return ctx.convertInterfaceExtends(node);
}

export function convertFlowDeclareClass(
  ctx: ConverterContext,
  node: OxcFlowDeclareClass,
  forceImplicit: boolean,
): RawNode {
  const extList: Array<RawNode> = [];
  const extNode = node.extends;
  if (extNode != null) {
    extList.push(convertDeclareClassExtends(ctx, extNode));
  }
  const out: RawNode = {
    type: 'DeclareClass',
    loc: locOf(node),
    id: ctx.convertIdentifier(node.id),
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    extends: extList,
    implements: node.implements.map(i => ctx.convertClassImplements(i)),
    mixins: node.mixins.map(m => ctx.convertInterfaceExtends(m)),
    body: ctx.convertObjectTypeFromMembers(
      node.body.body,
      node.body,
      false,
      false,
    ),
    range: rangeOf(node),
  };
  if (forceImplicit || !startsWithWord(ctx.sourceText, node.start, 'declare')) {
    out.implicitDeclare = true;
  }
  if (node.abstract === true) {
    out.abstract = true;
  }
  return out;
}

export function convertClassElement(
  ctx: ConverterContext,
  member: OxcNode,
): RawNode {
  switch (member.type) {
    case 'StaticBlock':
      return ctx.convertNode(member);

    case 'MethodDefinition': {
      if (member.value.type === 'TSEmptyBodyFunctionExpression') {
        const memberSpan = trimTrailingMemberSeparator(ctx.sourceText, member);
        const valSpan = trimTrailingMemberSeparator(
          ctx.sourceText,
          member.value,
        );
        const fnType = ctx.convertCallableToFunctionType(member.value);
        const out: RawNode = {
          type: 'DeclareMethodDefinition',
          loc: memberSpan.loc,
          key: ctx.convertNode(member.key),
          value: {
            type: 'TypeAnnotation',
            loc: valSpan.loc,
            typeAnnotation: fnType,
            range: valSpan.range,
          },
          static: member.static === true,
          optional: member.optional === true,
          computed: member.computed === true,
          kind:
            member.kind === 'get' || member.kind === 'set' ? member.kind : null,
          override: member.override === true,
          range: memberSpan.range,
        };
        if (member.accessibility != null) {
          out.tsAccessibility = member.accessibility;
        }
        return out;
      }
      return {
        type: 'MethodDefinition',
        loc: locOf(member),
        key: ctx.convertNode(member.key),
        value: ctx.convertFunction(member.value),
        kind: member.kind,
        static: member.static === true,
        computed: member.computed === true,
        decorators: member.decorators.map(d => ctx.convertNode(d)),
        override: member.override === true,
        tsAccessibility: member.accessibility ?? null,
        range: rangeOf(member),
      };
    }

    case 'TSAbstractMethodDefinition': {
      const out: RawNode = {
        type: 'AbstractMethodDefinition',
        loc: locOf(member),
        key: ctx.convertNode(member.key),
        value: ctx.convertCallableToFunctionType(member.value),
        computed: member.computed === true,
        range: rangeOf(member),
      };
      if (member.override === true) {
        out.override = true;
      }
      if (member.accessibility != null) {
        out.tsAccessibility = member.accessibility;
      }
      return out;
    }

    case 'PropertyDefinition':
    case 'AccessorProperty': {
      const val = member.value;
      const decorEnd =
        member.decorators.length > 0
          ? member.decorators[member.decorators.length - 1].end
          : member.start;
      const out: RawNode = {
        type: 'PropertyDefinition',
        loc: locOf(member),
        key: ctx.convertNode(member.key),
        value: val != null ? ctx.convertNode(val) : null,
        typeAnnotation:
          member.typeAnnotation != null
            ? ctx.convertTypeAnnotation(member.typeAnnotation)
            : null,
        computed: member.computed === true,
        static: member.static === true,
        variance: ctx.detectPropertyVariance(
          member,
          decorEnd,
          member.key.start,
          member.readonly === true,
          false,
        ),
        tsAccessibility: member.accessibility ?? null,
        declare: member.declare === true,
        optional: member.optional === true,
        override: member.override === true,
        decorators: member.decorators.map(d => ctx.convertNode(d)),
        range: rangeOf(member),
      };
      if (member.definite === true) {
        out.definite = true;
      }
      return out;
    }

    case 'TSAbstractPropertyDefinition':
    case 'TSAbstractAccessorProperty': {
      const decorEnd =
        member.decorators.length > 0
          ? member.decorators[member.decorators.length - 1].end
          : member.start;
      const out: RawNode = {
        type: 'AbstractPropertyDefinition',
        loc: locOf(member),
        key: ctx.convertNode(member.key),
        value: null,
        typeAnnotation:
          member.typeAnnotation != null
            ? ctx.convertTypeAnnotation(member.typeAnnotation)
            : null,
        computed: member.computed === true,
        variance: ctx.detectPropertyVariance(
          member,
          decorEnd,
          member.key.start,
          member.readonly === true,
          false,
        ),
        range: rangeOf(member),
      };
      if (member.override === true) {
        out.override = true;
      }
      if (member.accessibility != null) {
        out.tsAccessibility = member.accessibility;
      }
      return out;
    }

    case 'TSIndexSignature':
      return ctx.convertTSIndexSignature(member);

    case 'FlowObjectTypeIndexer':
      return ctx.convertFlowObjectTypeIndexer(member);

    default:
      return ctx.convertNode(member);
  }
}

function convertClassBody(ctx: ConverterContext, body: OxcClassBody): RawNode {
  const members: Array<RawNode> = [];
  for (let i = 0; i < body.body.length; i++) {
    members.push(convertClassElement(ctx, body.body[i]));
  }
  return {
    type: 'ClassBody',
    loc: locOf(body),
    body: members,
    range: rangeOf(body),
  };
}

export function convertClass(
  ctx: ConverterContext,
  node: OxcClassBase,
  inDeclareExport: boolean,
  allowAmbient: boolean = true,
): RawNode {
  if (
    node.type === 'ClassDeclaration' &&
    (inDeclareExport ||
      node.declare === true ||
      (allowAmbient && ctx.inAmbient))
  ) {
    return convertAmbientClassToDeclareClass(ctx, node, inDeclareExport);
  }

  const idNode = node.id;
  const superClass = node.superClass;
  const out: RawNode = {
    type: node.type,
    loc: locOf(node),
    id: idNode != null ? ctx.convertIdentifier(idNode) : null,
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    superClass: superClass != null ? ctx.convertNode(superClass) : null,
    implements: (node.implements ?? []).map(impl =>
      ctx.convertClassImplements(impl),
    ),
    body: convertClassBody(ctx, node.body),
    superTypeArguments:
      node.superTypeArguments != null
        ? ctx.convertTypeParameterInstantiation(node.superTypeArguments)
        : null,
    decorators: node.decorators.map(d => ctx.convertNode(d)),
    range: rangeOf(node),
  };
  if (node.abstract === true) {
    out.abstract = true;
  }
  return out;
}

export function convertParameterProperty(
  ctx: ConverterContext,
  node: OxcTSParameterProperty,
): RawNode {
  const param = node.parameter;
  let keyNode: OxcNode = param;
  let defaultVal: RawNode | null = null;
  if (param.type === 'AssignmentPattern') {
    keyNode = param.left;
    defaultVal = ctx.convertNode(param.right);
  }
  let typeAnnotation: RawNode | null = null;
  let optional = false;
  let cleanKey: RawNode;
  if (keyNode.type === 'Identifier') {
    typeAnnotation =
      keyNode.typeAnnotation != null
        ? ctx.convertTypeAnnotation(keyNode.typeAnnotation)
        : null;
    optional = keyNode.optional === true;
    const ks = identNameSpan(ctx.sourceText, keyNode);
    cleanKey = makeIdent(keyNode.name, ks.loc, ks.range, null, false);
  } else {
    cleanKey = ctx.convertNode(keyNode);
  }

  const decorEnd =
    node.decorators.length > 0
      ? node.decorators[node.decorators.length - 1].end
      : node.start;
  return {
    type: 'ParameterProperty',
    loc: locOf(node),
    key: cleanKey,
    value: defaultVal,
    typeAnnotation,
    computed: false,
    static: node.static === true,
    variance: ctx.detectPropertyVariance(
      node,
      decorEnd,
      keyNode.start,
      node.readonly === true,
      false,
    ),
    tsAccessibility: node.accessibility ?? null,
    declare: false,
    optional,
    decorators: node.decorators.map(d => ctx.convertNode(d)),
    range: rangeOf(node),
  };
}

export function convertRecordDeclaration(
  ctx: ConverterContext,
  node: OxcClassBase,
): RawNode {
  const impls = (node.implements ?? []).map(impl => ({
    type: 'RecordDeclarationImplements',
    loc: locOf(impl),
    id: ctx.convertExprToTypeIdentifier(impl.expression),
    typeArguments:
      impl.typeArguments != null
        ? ctx.convertTypeParameterInstantiation(impl.typeArguments)
        : null,
    range: rangeOf(impl),
  }));

  const elements: Array<RawNode> = [];
  for (let i = 0; i < node.body.body.length; i++) {
    const el = node.body.body[i];
    if (el.type === 'PropertyDefinition') {
      const key = ctx.convertNode(el.key);
      const typeAnnotation =
        el.typeAnnotation != null
          ? ctx.convertTypeAnnotation(el.typeAnnotation)
          : null;
      const val = el.value;
      if (el.static === true) {
        elements.push({
          type: 'RecordDeclarationStaticProperty',
          loc: locOf(el),
          key,
          typeAnnotation,
          value: val != null ? ctx.convertNode(val) : null,
          range: rangeOf(el),
        });
      } else {
        elements.push({
          type: 'RecordDeclarationProperty',
          loc: locOf(el),
          key,
          typeAnnotation,
          defaultValue: val != null ? ctx.convertNode(val) : null,
          range: rangeOf(el),
        });
      }
    } else {
      elements.push(convertClassElement(ctx, el));
    }
  }

  const idNode = node.id;
  return {
    type: 'RecordDeclaration',
    loc: locOf(node),
    id:
      idNode != null
        ? ctx.convertIdentifier(idNode)
        : makeIdent('_', locOf(node), rangeOf(node)),
    typeParameters:
      node.typeParameters != null
        ? ctx.convertTypeParameterDeclaration(node.typeParameters)
        : null,
    implements: impls,
    body: {
      type: 'RecordDeclarationBody',
      loc: locOf(node.body),
      elements,
      range: rangeOf(node.body),
    },
    range: rangeOf(node),
  };
}
