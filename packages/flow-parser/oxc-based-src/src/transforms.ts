/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {
  AssignmentPattern,
  BindingIdentifier,
  BindingPattern,
  BlockStatement,
  CallExpression,
  ESNode,
  ExportDefaultDeclaration,
  Expression,
  FlowComponentDeclaration,
  FlowRecordExpression,
  FunctionDeclaration,
  FunctionExpression,
  IdentifierName,
  IdentifierReference,
  ObjectExpression,
  ObjectPattern,
  ObjectProperty,
  Program,
  Range,
  RestElement,
  SourceLocation,
  Span,
  StaticMemberExpression,
  StringLiteral,
  TSAnyKeyword,
  TSEnumDeclaration,
  VariableDeclaration,
} from '../generated/ast';
import type { ParserOptions } from './options';
import { lowerMatchInProgram } from './matchLowering';
import { SimpleTransform } from './transform';

const { nodeWith } = SimpleTransform;

const ZERO_LOC: SourceLocation = {
  source: null,
  start: { line: 1, column: 0 },
  end: { line: 1, column: 0 },
};

function spanOf(base?: Partial<Span> | null): Span {
  const loc = base?.loc ?? ZERO_LOC;
  const range: Range = base?.range ?? [0, 0];
  return {
    start: range[0],
    end: range[1],
    range,
    loc,
  };
}

function identRef(name: string, base?: Partial<Span> | null): IdentifierReference {
  return {
    type: 'Identifier',
    name,
    ...spanOf(base),
  };
}

function identName(name: string, base?: Partial<Span> | null): IdentifierName {
  return {
    type: 'Identifier',
    name,
    ...spanOf(base),
  };
}

function bindingIdent(name: string, base?: Partial<Span> | null): BindingIdentifier {
  return {
    type: 'Identifier',
    name,
    ...spanOf(base),
  };
}

function strLit(value: string, base?: Partial<Span> | null): StringLiteral {
  return {
    type: 'Literal',
    value,
    raw: JSON.stringify(value),
    ...spanOf(base),
  };
}

function callExpr(
  callee: Expression,
  args: Array<Expression>,
  base?: Partial<Span> | null,
): CallExpression {
  return {
    type: 'CallExpression',
    callee,
    arguments: args,
    optional: false,
    typeArguments: null,
    ...spanOf(base),
  };
}

function memberExpr(
  object: Expression,
  property: IdentifierName,
  base?: Partial<Span> | null,
): StaticMemberExpression {
  return {
    type: 'MemberExpression',
    object,
    property,
    computed: false,
    optional: false,
    ...spanOf(base),
  };
}

function constDecl(
  id: BindingPattern,
  init: Expression | null,
  base?: Partial<Span> | null,
): VariableDeclaration {
  return {
    type: 'VariableDeclaration',
    kind: 'const',
    declare: false,
    declarations: [
      {
        type: 'VariableDeclarator',
        id,
        init,
        definite: false,
        ...spanOf(base),
      },
    ],
    ...spanOf(base),
  };
}

function isStrippableDeclaration(decl: ESNode | null | undefined): boolean {
  if (decl == null) {
    return false;
  }
  const rec = decl as unknown as { declare?: boolean; importKind?: string };
  if (rec.declare === true) {
    return true;
  }
  switch (decl.type) {
    case 'TSTypeAliasDeclaration':
    case 'TSInterfaceDeclaration':
    case 'TSDeclareFunction':
    case 'TSTypeAnnotation':
    case 'FlowOpaqueTypeDeclaration':
    case 'FlowDeclareClass':
    case 'FlowDeclareFunction':
    case 'FlowDeclareModuleExports':
      return true;
    case 'TSImportEqualsDeclaration':
      return rec.importKind === 'type';
    default:
      return false;
  }
}

function stripFlowTypes(program: Program, _options?: ParserOptions): Program {
  return SimpleTransform.transformProgram(program, {
    transform(node: ESNode): ESNode | ReadonlyArray<ESNode> | null {
      switch (node.type) {
        case 'TSAsExpression':
        case 'TSSatisfiesExpression':
        case 'TSNonNullExpression':
        case 'TSTypeAssertion':
        case 'TSInstantiationExpression':
        case 'FlowTypeCastExpression':
          return node.expression;

        case 'TSTypeAliasDeclaration':
        case 'TSInterfaceDeclaration':
        case 'TSDeclareFunction':
        case 'FlowOpaqueTypeDeclaration':
        case 'FlowDeclareClass':
        case 'FlowDeclareFunction':
        case 'FlowDeclareModuleExports':
          return null;

        case 'TSModuleDeclaration':
        case 'TSEnumDeclaration':
        case 'VariableDeclaration':
        case 'FunctionDeclaration':
        case 'ClassDeclaration':
        case 'FlowComponentDeclaration':
          if (node.declare === true) {
            return null;
          }
          break;

        case 'TSImportEqualsDeclaration':
          if (node.importKind === 'type') {
            return null;
          }
          return node;

        case 'ImportDeclaration':
          if (node.importKind === 'type' || node.importKind === 'typeof') {
            return null;
          }
          if (Array.isArray(node.specifiers) && node.specifiers.length > 0) {
            const kept = node.specifiers.filter(
              s =>
                s.type !== 'ImportSpecifier' ||
                (s.importKind !== 'type' && s.importKind !== 'typeof'),
            );
            if (kept.length === 0) {
              return null;
            }
            if (kept.length !== node.specifiers.length) {
              return nodeWith(node, { specifiers: kept });
            }
          }
          return node;

        case 'ExportNamedDeclaration':
          if (node.exportKind === 'type') {
            return null;
          }
          if (node.declaration != null && isStrippableDeclaration(node.declaration)) {
            return null;
          }
          if (Array.isArray(node.specifiers) && node.specifiers.length > 0) {
            const kept = node.specifiers.filter(
              s => s.type !== 'ExportSpecifier' || s.exportKind !== 'type',
            );
            if (kept.length === 0 && node.declaration == null) {
              return null;
            }
            if (kept.length !== node.specifiers.length) {
              return nodeWith(node, { specifiers: kept });
            }
          }
          return node;

        case 'ExportAllDeclaration': {
          const rec = node as unknown as { declare?: boolean };
          if (node.exportKind === 'type' || rec.declare === true) {
            return null;
          }
          return node;
        }

        case 'ExportDefaultDeclaration':
          if (
            node.exportKind === 'type' ||
            isStrippableDeclaration(node.declaration as ESNode)
          ) {
            return null;
          }
          return node;

        case 'CallExpression':
        case 'NewExpression':
        case 'TaggedTemplateExpression':
        case 'JSXOpeningElement':
        case 'FlowRecordExpression':
          if (node.typeArguments != null) {
            return nodeWith(node, { typeArguments: null });
          }
          return node;

        case 'Identifier':
        case 'ObjectPattern':
        case 'ArrayPattern':
        case 'RestElement': {
          const pat = node as unknown as {
            typeAnnotation?: unknown;
            optional?: boolean;
          };
          if (pat.typeAnnotation != null || pat.optional === true) {
            return nodeWith(node, {
              typeAnnotation: null,
              optional: false,
            } as Partial<typeof node>);
          }
          return node;
        }

        case 'VariableDeclarator':
          if (node.definite === true) {
            return nodeWith(node, { definite: false });
          }
          return node;

        case 'FunctionExpression':
        case 'ArrowFunctionExpression':
        case 'ClassExpression':
          break;

        case 'PropertyDefinition':
        case 'AccessorProperty':
          if (node.declare === true) {
            return null;
          }
          if (
            node.typeAnnotation != null ||
            node.optional === true ||
            node.definite === true ||
            node.readonly === true ||
            node.override === true ||
            node.accessibility != null
          ) {
            return nodeWith(node, {
              typeAnnotation: null,
              optional: false,
              definite: false,
              readonly: false,
              override: false,
              accessibility: null,
            });
          }
          return node;

        case 'MethodDefinition':
          if (node.value.type === 'TSEmptyBodyFunctionExpression') {
            return null;
          }
          if (
            node.optional === true ||
            node.override === true ||
            node.accessibility != null
          ) {
            return nodeWith(node, {
              optional: false,
              override: false,
              accessibility: null,
            });
          }
          return node;

        case 'TSParameterProperty':
          return node.parameter;

        case 'TSIndexSignature':
        case 'TSAbstractMethodDefinition':
        case 'TSAbstractPropertyDefinition':
        case 'TSAbstractAccessorProperty':
          return null;
      }

      if (
        node.type === 'FunctionDeclaration' ||
        node.type === 'FunctionExpression' ||
        node.type === 'ArrowFunctionExpression' ||
        node.type === 'FlowHookDeclaration'
      ) {
        const params =
          node.params.length > 0 &&
          node.params[0].type === 'Identifier' &&
          node.params[0].name === 'this'
            ? node.params.slice(1)
            : node.params;
        return nodeWith(node, {
          params,
          returnType: null,
          typeParameters: null,
        });
      }

      if (node.type === 'FlowComponentDeclaration') {
        return nodeWith(node, {
          typeParameters: null,
          renders: null,
        });
      }

      if (node.type === 'ClassDeclaration' || node.type === 'ClassExpression') {
        return nodeWith(node, {
          abstract: false,
          typeParameters: null,
          superTypeArguments: null,
          implements: [],
        });
      }

      return node;
    },
  });
}

function anyKeyword(base?: Partial<Span> | null): TSAnyKeyword {
  return {
    type: 'TSAnyKeyword',
    ...spanOf(base),
  };
}

/**
 * Mirrors `oxidized-src/estree/StripFlowTypesForBabel.js`: preserves Flow/TS
 * types supported by Babel 7 while downgrading unsupported type constructs to
 * `any` or `declare const`.
 */
function stripFlowTypesForBabel(
  program: Program,
  _options?: ParserOptions,
): Program {
  return SimpleTransform.transformProgram(program, {
    transform(node: ESNode): ESNode | ReadonlyArray<ESNode> | null {
      switch (node.type) {
        case 'TSIndexedAccessType':
        case 'FlowOptionalIndexedAccessType':
        case 'TSConditionalType':
        case 'TSInferType':
        case 'TSMappedType':
        case 'FlowComponentType':
        case 'TSTypeOperator':
        case 'TSTypePredicate':
        case 'TSNamedTupleMember':
          return anyKeyword(node);

        case 'FlowFunctionType':
          if (node.hook === true) {
            return anyKeyword(node);
          }
          return node;

        case 'TSEnumDeclaration':
        case 'TSModuleDeclaration':
          if (node.declare === true && node.id.type === 'Identifier') {
            const idWithAny = nodeWith(node.id, {
              typeAnnotation: {
                type: 'TSTypeAnnotation',
                typeAnnotation: anyKeyword(node),
                ...spanOf(node),
              },
            });
            return {
              type: 'VariableDeclaration',
              kind: 'const',
              declare: true,
              declarations: [
                {
                  type: 'VariableDeclarator',
                  id: idWithAny as unknown as BindingPattern,
                  init: null,
                  definite: false,
                  ...spanOf(node),
                },
              ],
              ...spanOf(node),
            };
          }
          return node;

        case 'FunctionDeclaration':
        case 'FunctionExpression':
        case 'FlowHookDeclaration':
          if (
            node.params.length > 0 &&
            node.params[0].type === 'Identifier' &&
            node.params[0].name === 'this'
          ) {
            return nodeWith(node, { params: node.params.slice(1) });
          }
          return node;

        default:
          return node;
      }
    },
  });
}

function enumMemberName(id: TSEnumDeclaration['body']['members'][number]['id']): string {
  if (id.type === 'Identifier') {
    return id.name;
  }
  if (id.type === 'Literal') {
    return String(id.value);
  }
  return id.quasis.map(q => q.value.cooked ?? q.value.raw).join('');
}

function buildEnumVarDecl(
  node: TSEnumDeclaration,
  options?: ParserOptions,
): VariableDeclaration {
  const getRuntime = options?.transformOptions?.TransformEnumSyntax?.getRuntime;
  const members = node.body.members;
  const runtimeExpr: Expression =
    typeof getRuntime === 'function'
      ? getRuntime()
      : callExpr(identRef('require', node), [strLit('flow-enums-runtime', node)], node);

  const explicitType = node.body.explicitType ?? null;
  const allDefaulted = members.every(m => m.initializer == null);
  const mirrored =
    allDefaulted && (explicitType == null || explicitType === 'string');

  let init: Expression;
  if (mirrored) {
    init = callExpr(
      memberExpr(runtimeExpr, identName('Mirrored', node), node),
      [
        {
          type: 'ArrayExpression',
          elements: members.map(m => strLit(enumMemberName(m.id), m)),
          ...spanOf(node),
        },
      ],
      node,
    );
  } else {
    const props: Array<ObjectProperty> = members.map(m => {
      const memberName = enumMemberName(m.id);
      const value: Expression =
        m.initializer != null
          ? m.initializer
          : explicitType === 'symbol'
            ? callExpr(identRef('Symbol', m), [strLit(memberName, m)], m)
            : strLit(memberName, m);
      return {
        type: 'Property',
        key: m.id,
        value,
        kind: 'init',
        method: false,
        shorthand: false,
        computed: false,
        ...spanOf(m),
      };
    });
    const objExpr: ObjectExpression = {
      type: 'ObjectExpression',
      properties: props,
      ...spanOf(node),
    };
    init = callExpr(runtimeExpr, [objExpr], node);
  }

  return constDecl(node.id, init, node);
}

function transformEnumSyntax(
  program: Program,
  options?: ParserOptions,
): Program {
  return SimpleTransform.transformProgram(program, {
    transform(node: ESNode): ESNode | ReadonlyArray<ESNode> | null {
      if (
        node.type === 'ExportDefaultDeclaration' &&
        node.declaration.type === 'TSEnumDeclaration' &&
        node.declaration.declare !== true
      ) {
        const enumDecl = node.declaration;
        const defaultExport: ExportDefaultDeclaration = {
          type: 'ExportDefaultDeclaration',
          declaration: identRef(enumDecl.id.name, enumDecl.id),
          exportKind: 'value',
          ...spanOf(node),
        };
        return [buildEnumVarDecl(enumDecl, options), defaultExport];
      }
      if (node.type === 'TSEnumDeclaration' && node.declare !== true) {
        return buildEnumVarDecl(node, options);
      }
      return node;
    },
  });
}

function buildComponentDecl(
  node: FlowComponentDeclaration,
  react19: boolean,
):
  | { readonly isVarDecl: true; readonly node: VariableDeclaration }
  | { readonly isVarDecl: false; readonly node: FunctionDeclaration } {
  const compParams = node.params;
  const props: Array<ObjectPattern['properties'][number]> = [];
  let refParam: FlowComponentDeclaration['params']['items'][number] | null = null;

  for (const param of compParams.items) {
    const propName =
      param.name.type === 'Identifier' ? param.name.name : param.name.value;
    if (!react19 && propName === 'ref') {
      refParam = param;
      continue;
    }
    const value: BindingPattern | AssignmentPattern =
      param.initializer != null
        ? {
            type: 'AssignmentPattern',
            left: param.local,
            right: param.initializer,
            ...spanOf(param),
          }
        : param.local;
    props.push({
      type: 'Property',
      key: param.name,
      value,
      kind: 'init',
      method: false,
      shorthand: param.shorthand === true,
      computed: false,
      ...spanOf(param),
    } as unknown as ObjectPattern['properties'][number]);
  }

  if (compParams.rest != null) {
    const restArg = compParams.rest.argument;
    if (restArg.type === 'ObjectPattern') {
      props.push(...restArg.properties);
    } else {
      const restElem: RestElement = {
        type: 'RestElement',
        argument: restArg,
        typeAnnotation: compParams.rest.typeAnnotation ?? null,
        ...spanOf(compParams.rest),
      };
      props.push(restElem as unknown as ObjectPattern['properties'][number]);
    }
  }

  const propsParam: BindingPattern | null =
    props.length > 0
      ? {
          type: 'ObjectPattern',
          properties: props,
          ...spanOf(compParams),
        }
      : refParam != null
        ? bindingIdent('_$$empty_props_placeholder$$', compParams)
        : null;

  const fnParams: Array<FunctionDeclaration['params'][number]> = [];
  if (propsParam != null) {
    fnParams.push(propsParam as FunctionDeclaration['params'][number]);
  }
  if (refParam != null) {
    const refBinding: BindingPattern | AssignmentPattern =
      refParam.initializer != null
        ? {
            type: 'AssignmentPattern',
            left: refParam.local,
            right: refParam.initializer,
            ...spanOf(refParam),
          }
        : refParam.local;
    fnParams.push(refBinding as FunctionDeclaration['params'][number]);
  }

  const body: BlockStatement =
    node.body ?? { type: 'BlockStatement', body: [], ...spanOf(node) };

  if (refParam != null) {
    const fnExpr: FunctionExpression = {
      type: 'FunctionExpression',
      id: bindingIdent(node.id.name, node.id),
      generator: false,
      async: node.async === true,
      expression: false,
      params: fnParams,
      body,
      typeParameters: null,
      returnType: null,
      declare: false,
      ...spanOf(node),
    };
    const forwardRefCall = callExpr(
      memberExpr(identRef('React', node), identName('forwardRef', node), node),
      [fnExpr],
      node,
    );
    return {
      isVarDecl: true,
      node: constDecl(node.id, forwardRefCall, node),
    };
  }

  return {
    isVarDecl: false,
    node: {
      type: 'FunctionDeclaration',
      id: node.id,
      generator: false,
      async: node.async === true,
      expression: false,
      params: fnParams,
      body,
      typeParameters: null,
      returnType: null,
      declare: false,
      ...spanOf(node),
    },
  };
}

function transformComponentSyntax(
  program: Program,
  options?: ParserOptions,
): Program {
  const react19 = options?.reactRuntimeTarget === '19';

  return SimpleTransform.transformProgram(program, {
    transform(node: ESNode): ESNode | ReadonlyArray<ESNode> | null {
      if (
        node.type === 'ExportDefaultDeclaration' &&
        node.declaration.type === 'FlowComponentDeclaration' &&
        node.declaration.declare !== true
      ) {
        const compDecl = node.declaration;
        const built = buildComponentDecl(compDecl, react19);
        if (built.isVarDecl) {
          const defaultExport: ExportDefaultDeclaration = {
            type: 'ExportDefaultDeclaration',
            declaration: identRef(compDecl.id.name, compDecl.id),
            exportKind: 'value',
            ...spanOf(node),
          };
          return [built.node, defaultExport];
        }
        return nodeWith(node, { declaration: built.node });
      }

      if (node.type !== 'FlowComponentDeclaration' || node.declare === true) {
        return node;
      }

      return buildComponentDecl(node, react19).node;
    },
  });
}

function transformRecordSyntax(
  program: Program,
  _options?: ParserOptions,
): Program {
  return SimpleTransform.transformProgram(program, {
    transform(node: ESNode): ESNode | ReadonlyArray<ESNode> | null {
      if (node.type === 'FlowRecordExpression') {
        const rec = node as FlowRecordExpression;
        return {
          type: 'NewExpression',
          callee: rec.constructor,
          arguments: [rec.properties],
          typeArguments: null,
          ...spanOf(rec),
        };
      }
      return node;
    },
  });
}

function transformMatchSyntax(
  program: Program,
  _options?: ParserOptions,
): Program {
  return lowerMatchInProgram(program);
}

export const Transforms = {
  transformEnumSyntax,
  transformMatchSyntax,
  transformComponentSyntax,
  transformRecordSyntax,
  stripFlowTypesForBabel,
  stripFlowTypes,
};
