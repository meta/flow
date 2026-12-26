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

import type {Comment, DocblockMetadata, Program, Token} from 'flow-estree';
import type {ParserOptions} from '../ParserOptions';
import type {
  OxcCallableSignature,
  OxcClassBase,
  OxcExportAllDeclaration,
  OxcExportDefaultDeclaration,
  OxcExportNamedDeclaration,
  OxcFlowComponentDeclaration,
  OxcFlowComponentType,
  OxcFlowDeclareClass,
  OxcFlowDeclareFunction,
  OxcFlowFunctionType,
  OxcFlowMatchExpressionCase,
  OxcFlowMatchStatementCase,
  OxcFlowObjectTypeIndexer,
  OxcFlowOpaqueTypeDeclaration,
  OxcFlowRendersType,
  OxcFunctionLike,
  OxcIdentifier,
  OxcImportDeclaration,
  OxcLiteral,
  OxcNode,
  OxcPrivateIdentifier,
  OxcProgram,
  OxcSpan,
  OxcTSClassImplements,
  OxcTSEnumDeclaration,
  OxcTSImportEqualsDeclaration,
  OxcTSIndexSignature,
  OxcTSInterfaceDeclaration,
  OxcTSInterfaceHeritage,
  OxcTSMappedType,
  OxcTSModuleDeclaration,
  OxcTSParameterProperty,
  OxcTSTypeAliasDeclaration,
  OxcTSTypeAnnotation,
  OxcTSTypeParameter,
  OxcTSTypeParameterDeclaration,
  OxcTSTypeParameterInstantiation,
  OxcVariableDeclaration,
} from './OxcAST';
import type {ConverterContext, RawNode, TrimmedSpan} from './converterUtils';

import {
  convertAnonymousIdentToType,
  convertCallableToFunctionType,
  convertCallableToHookType,
  convertFlowComponentType,
  convertFlowFunctionType,
  convertTupleElement,
  isInexactTuple,
} from './convertCallableAndTupleTypes';
import {
  convertClass,
  convertClassElement,
  convertFlowComponentDeclaration,
  convertFlowDeclareClass,
  convertFlowDeclareFunction,
  convertFlowHookDeclaration,
  convertFunction,
  convertParameterProperty,
  convertRecordDeclaration,
  convertTSDeclareFunction,
  convertVariableDeclaration,
  convertVariableDeclarator,
} from './convertDeclarations';
import {
  convertExpressionPatternOrJSX,
  convertLiteral,
} from './convertExpressionsAndJSX';
import {
  convertEnumDeclaration,
  convertExportAllDeclaration,
  convertExportDefaultDeclaration,
  convertExportNamedDeclaration,
  convertExportSpecifier,
  convertImportDeclaration,
  convertImportEqualsDeclaration,
  convertImportSpecifier,
  convertInterfaceDeclaration,
  convertMatchCase,
  convertMatchPattern,
  convertModuleDeclaration,
  convertOpaqueTypeDeclaration,
  convertTypeAliasDeclaration,
} from './convertModulesAndMatch';
import {
  convertComputedKeyToFlowType,
  convertFlowObjectTypeIndexer,
  convertMappedType,
  convertObjectTypeFromMembers,
  convertTSIndexSignature,
  detectPropertyVariance,
} from './convertObjectTypes';
import {
  convertClassImplements,
  convertExprToTypeIdentifier,
  convertInterfaceExtends,
  convertRendersType,
  convertTSTypeName,
  convertTypeAnnotation,
  convertTypeNode,
  convertTypeParameter,
  convertTypeParameterDeclaration,
  convertTypeParameterInstantiation,
} from './convertTypes';
import {
  convertBlockComment,
  convertComment,
  convertInterpreter,
  convertToken,
  decodeTemplateCookedLenient,
  isAmbientFilename,
  isTypeScriptFilename,
  locOf,
  rangeOf,
} from './converterUtils';

class OxcToFlowESTreeConverter implements ConverterContext {
  readonly sourceText: string;
  readonly isTsFile: boolean;
  inAmbient: boolean;

  constructor(sourceText: string, sourceFilename: ?string) {
    this.sourceText = sourceText;
    this.isTsFile = isTypeScriptFilename(sourceFilename);
    this.inAmbient = isAmbientFilename(sourceFilename);
  }

  convertProgram(program: OxcProgram): Program {
    const body = this.convertStatementList(program.body);
    const comments: Array<Comment> = program.comments.map(convertComment);
    const interpreter = convertInterpreter(program.interpreter);

    let docblock: DocblockMetadata | null = null;
    const origDocblock = program.docblock;
    if (origDocblock != null) {
      const origComment = origDocblock.comment;
      const idx = program.comments.indexOf(origComment);
      const indexed = idx >= 0 ? comments[idx] : null;
      const convertedComment =
        indexed != null && indexed.type === 'Block'
          ? indexed
          : convertBlockComment(origComment);
      docblock = {
        directives: origDocblock.directives,
        comment: convertedComment,
      };
    }

    let tokens: Array<Token> | void;
    if (program.tokens !== undefined) {
      tokens = program.tokens.map(convertToken);
      if (
        interpreter != null &&
        (tokens.length === 0 || tokens[0].range[0] !== interpreter.range[0])
      ) {
        tokens.unshift({
          type: 'Punctuator',
          loc: interpreter.loc,
          value: interpreter.value,
          range: interpreter.range,
        });
      }
    }

    const out: RawNode = {
      type: 'Program',
      loc: locOf(program),
      body,
      comments,
      interpreter,
      ...(tokens !== undefined ? {tokens} : {}),
      errors: program.errors ?? [],
      range: rangeOf(program),
      sourceType: program.sourceType,
      docblock,
    };

    // $FlowExpectedError[incompatible-type] - unparented ESTree Program returned by parser
    return out;
  }

  convertStatementList(stmts: ReadonlyArray<OxcNode>): Array<RawNode> {
    const out: Array<RawNode> = [];
    for (let i = 0; i < stmts.length; i++) {
      out.push(this.convertNode(stmts[i]));
    }
    return out;
  }

  convertNode(node: OxcNode): RawNode {
    switch (node.type) {
      // ---------- Primitives ----------
      case 'Literal':
        return this.convertLiteral(node, false);

      case 'Identifier':
        return this.convertIdentifier(node);

      case 'PrivateIdentifier':
        return this.convertPrivateIdentifier(node);

      case 'ThisExpression':
      case 'Super':
      case 'EmptyStatement':
      case 'DebuggerStatement':
      case 'JSXOpeningFragment':
      case 'JSXClosingFragment':
      case 'JSXEmptyExpression':
        return {
          type: node.type,
          loc: locOf(node),
          range: rangeOf(node),
        };

      case 'TemplateElement':
        return {
          type: 'TemplateElement',
          loc: locOf(node),
          tail: node.tail,
          value: {
            cooked:
              node.value.cooked != null
                ? node.value.cooked
                : decodeTemplateCookedLenient(node.value.raw),
            raw: node.value.raw,
          },
          range: rangeOf(node),
        };

      // ---------- Statements ----------
      case 'ExpressionStatement':
        return {
          type: 'ExpressionStatement',
          loc: locOf(node),
          expression: this.convertNode(node.expression),
          directive: typeof node.directive === 'string' ? node.directive : null,
          range: rangeOf(node),
        };

      case 'BlockStatement':
      case 'StaticBlock': {
        const prevAmbient = this.inAmbient;
        this.inAmbient = false;
        let body;
        try {
          body = this.convertStatementList(node.body);
        } finally {
          this.inAmbient = prevAmbient;
        }
        return {
          type: node.type,
          loc: locOf(node),
          body,
          range: rangeOf(node),
        };
      }

      case 'IfStatement':
        return {
          type: 'IfStatement',
          loc: locOf(node),
          test: this.convertNode(node.test),
          consequent: this.convertNode(node.consequent),
          alternate:
            node.alternate != null ? this.convertNode(node.alternate) : null,
          range: rangeOf(node),
        };

      case 'LabeledStatement':
        return {
          type: 'LabeledStatement',
          loc: locOf(node),
          label: this.convertIdentifier(node.label),
          body: this.convertNode(node.body),
          range: rangeOf(node),
        };

      case 'BreakStatement':
        return {
          type: 'BreakStatement',
          loc: locOf(node),
          label: node.label != null ? this.convertIdentifier(node.label) : null,
          range: rangeOf(node),
        };

      case 'ContinueStatement':
        return {
          type: 'ContinueStatement',
          loc: locOf(node),
          label: node.label != null ? this.convertIdentifier(node.label) : null,
          range: rangeOf(node),
        };

      case 'WithStatement':
        return {
          type: 'WithStatement',
          loc: locOf(node),
          object: this.convertNode(node.object),
          body: this.convertNode(node.body),
          range: rangeOf(node),
        };

      case 'SwitchStatement':
        return {
          type: 'SwitchStatement',
          loc: locOf(node),
          discriminant: this.convertNode(node.discriminant),
          cases: node.cases.map(c => this.convertNode(c)),
          range: rangeOf(node),
        };

      case 'SwitchCase':
        return {
          type: 'SwitchCase',
          loc: locOf(node),
          test: node.test != null ? this.convertNode(node.test) : null,
          consequent: this.convertStatementList(node.consequent),
          range: rangeOf(node),
        };

      case 'ReturnStatement':
        return {
          type: 'ReturnStatement',
          loc: locOf(node),
          argument:
            node.argument != null ? this.convertNode(node.argument) : null,
          range: rangeOf(node),
        };

      case 'ThrowStatement':
        return {
          type: 'ThrowStatement',
          loc: locOf(node),
          argument: this.convertNode(node.argument),
          range: rangeOf(node),
        };

      case 'TryStatement':
        return {
          type: 'TryStatement',
          loc: locOf(node),
          block: this.convertNode(node.block),
          handler: node.handler != null ? this.convertNode(node.handler) : null,
          finalizer:
            node.finalizer != null ? this.convertNode(node.finalizer) : null,
          range: rangeOf(node),
        };

      case 'CatchClause':
        return {
          type: 'CatchClause',
          loc: locOf(node),
          param: node.param != null ? this.convertNode(node.param) : null,
          body: this.convertNode(node.body),
          range: rangeOf(node),
        };

      case 'WhileStatement':
        return {
          type: 'WhileStatement',
          loc: locOf(node),
          body: this.convertNode(node.body),
          test: this.convertNode(node.test),
          range: rangeOf(node),
        };

      case 'DoWhileStatement':
        return {
          type: 'DoWhileStatement',
          loc: locOf(node),
          body: this.convertNode(node.body),
          test: this.convertNode(node.test),
          range: rangeOf(node),
        };

      case 'ForStatement':
        return {
          type: 'ForStatement',
          loc: locOf(node),
          init: node.init != null ? this.convertNode(node.init) : null,
          test: node.test != null ? this.convertNode(node.test) : null,
          update: node.update != null ? this.convertNode(node.update) : null,
          body: this.convertNode(node.body),
          range: rangeOf(node),
        };

      case 'ForInStatement':
        return {
          type: 'ForInStatement',
          loc: locOf(node),
          left: this.convertNode(node.left),
          right: this.convertNode(node.right),
          body: this.convertNode(node.body),
          range: rangeOf(node),
        };

      case 'ForOfStatement':
        return {
          type: 'ForOfStatement',
          loc: locOf(node),
          left: this.convertNode(node.left),
          right: this.convertNode(node.right),
          body: this.convertNode(node.body),
          await: node.await === true,
          range: rangeOf(node),
        };

      // ---------- Declarations ----------
      case 'VariableDeclaration':
        return this.convertVariableDeclaration(node, false);

      case 'VariableDeclarator':
        return convertVariableDeclarator(this, node);

      case 'FunctionDeclaration':
      case 'FunctionExpression':
      case 'ArrowFunctionExpression':
        return this.convertFunction(node);

      case 'TSDeclareFunction':
        return this.convertTSDeclareFunction(node, false);

      case 'FlowDeclareFunction':
        return this.convertFlowDeclareFunction(node, false);

      case 'FlowHookDeclaration':
        return this.convertFlowHookDeclaration(node, false);

      case 'FlowComponentDeclaration':
        return this.convertFlowComponentDeclaration(node, false);

      case 'ClassDeclaration':
      case 'ClassExpression':
        return this.convertClass(node, false);

      case 'FlowDeclareClass':
        return this.convertFlowDeclareClass(node, false);

      case 'FlowRecordDeclaration':
        return this.convertRecordDeclaration(node);

      case 'TSEnumDeclaration':
        return this.convertEnumDeclaration(node, false);

      case 'TSTypeAliasDeclaration':
        return this.convertTypeAliasDeclaration(node, false);

      case 'FlowOpaqueTypeDeclaration':
        return this.convertOpaqueTypeDeclaration(node, false);

      case 'TSInterfaceDeclaration':
        return this.convertInterfaceDeclaration(node, false);

      case 'TSModuleDeclaration':
        return this.convertModuleDeclaration(node);

      case 'FlowDeclareModuleExports':
        return {
          type: 'DeclareModuleExports',
          loc: locOf(node),
          typeAnnotation: this.convertTypeAnnotation(node.typeAnnotation),
          range: rangeOf(node),
        };

      // ---------- Imports / Exports ----------
      case 'ImportDeclaration':
        return this.convertImportDeclaration(node);

      case 'ImportDefaultSpecifier':
        return {
          type: 'ImportDefaultSpecifier',
          loc: locOf(node),
          local: this.convertIdentifier(node.local),
          range: rangeOf(node),
        };

      case 'ImportNamespaceSpecifier':
        return {
          type: 'ImportNamespaceSpecifier',
          loc: locOf(node),
          local: this.convertIdentifier(node.local),
          range: rangeOf(node),
        };

      case 'ImportSpecifier':
        return convertImportSpecifier(this, node, 'value');

      case 'ImportAttribute':
        return {
          type: 'ImportAttribute',
          loc: locOf(node),
          key: this.convertNode(node.key),
          value: this.convertLiteral(node.value, false),
          range: rangeOf(node),
        };

      case 'ImportExpression':
        return {
          type: 'ImportExpression',
          loc: locOf(node),
          source: this.convertNode(node.source),
          options: node.options != null ? this.convertNode(node.options) : null,
          phase: node.phase ?? null,
          range: rangeOf(node),
        };

      case 'TSImportEqualsDeclaration':
        return this.convertImportEqualsDeclaration(node, false, node);

      case 'TSExternalModuleReference':
        return {
          type: 'ExternalModuleReference',
          loc: locOf(node),
          expression: this.convertLiteral(node.expression, false),
          range: rangeOf(node),
        };

      case 'ExportNamedDeclaration':
        return this.convertExportNamedDeclaration(node);

      case 'ExportDefaultDeclaration':
        return this.convertExportDefaultDeclaration(node);

      case 'ExportAllDeclaration':
        return this.convertExportAllDeclaration(node);

      case 'ExportSpecifier':
      case 'ExportNamespaceSpecifier':
        return convertExportSpecifier(this, node);

      case 'TSExportAssignment':
        return {
          type: 'ExportAssignment',
          loc: locOf(node),
          expression: this.convertNode(node.expression),
          range: rangeOf(node),
        };

      case 'TSNamespaceExportDeclaration':
        return {
          type: 'NamespaceExportDeclaration',
          loc: locOf(node),
          id: this.convertIdentifier(node.id),
          range: rangeOf(node),
        };

      case 'TSTypeAnnotation':
        return this.convertTypeAnnotation(node);

      default: {
        const expr = convertExpressionPatternOrJSX(this, node);
        if (expr != null) {
          return expr;
        }
        return this.convertTypeNode(node);
      }
    }
  }

  convertIdentifier(node: OxcIdentifier): RawNode {
    return {
      type: 'Identifier',
      loc: locOf(node),
      name: node.name,
      typeAnnotation:
        node.typeAnnotation != null
          ? this.convertTypeAnnotation(node.typeAnnotation)
          : null,
      optional: node.optional === true,
      range: rangeOf(node),
    };
  }

  convertPrivateIdentifier(node: OxcPrivateIdentifier): RawNode {
    return {
      type: 'PrivateIdentifier',
      loc: locOf(node),
      name: node.name,
      typeAnnotation: null,
      optional: false,
      range: rangeOf(node),
    };
  }

  convertLiteral(node: OxcLiteral, decodeJsx: boolean): RawNode {
    return convertLiteral(node, decodeJsx);
  }

  // ---------- Delegated ConverterContext methods ----------
  convertTypeNode(node: OxcNode): RawNode {
    return convertTypeNode(this, node);
  }
  convertTypeAnnotation(node: OxcTSTypeAnnotation): RawNode {
    return convertTypeAnnotation(this, node);
  }
  convertTypeParameterDeclaration(
    node: OxcTSTypeParameterDeclaration,
  ): RawNode {
    return convertTypeParameterDeclaration(this, node);
  }
  convertTypeParameter(p: OxcTSTypeParameter, isInfer?: boolean): RawNode {
    return convertTypeParameter(this, p, isInfer);
  }
  convertTypeParameterInstantiation(
    node: OxcTSTypeParameterInstantiation,
  ): RawNode {
    return convertTypeParameterInstantiation(this, node);
  }
  convertInterfaceExtends(node: OxcTSInterfaceHeritage): RawNode {
    return convertInterfaceExtends(this, node);
  }
  convertClassImplements(node: OxcTSClassImplements): RawNode {
    return convertClassImplements(this, node);
  }
  convertExprToTypeIdentifier(node: OxcNode): RawNode {
    return convertExprToTypeIdentifier(this, node);
  }
  convertTSTypeName(node: OxcNode): RawNode {
    return convertTSTypeName(this, node);
  }
  convertRendersType(node: OxcFlowRendersType): RawNode {
    return convertRendersType(this, node);
  }
  convertTupleElement(el: OxcNode): RawNode {
    return convertTupleElement(this, el);
  }
  isInexactTuple(node: OxcSpan, elems: ReadonlyArray<OxcNode>): boolean {
    return isInexactTuple(this, node, elems);
  }
  convertMappedType(node: OxcTSMappedType): RawNode {
    return convertMappedType(this, node);
  }
  convertFlowFunctionType(node: OxcFlowFunctionType): RawNode {
    return convertFlowFunctionType(this, node);
  }
  convertAnonymousIdentToType(p: OxcIdentifier): RawNode {
    return convertAnonymousIdentToType(this, p);
  }
  convertCallableToFunctionType(
    node: OxcCallableSignature,
    span?: TrimmedSpan,
  ): RawNode {
    return convertCallableToFunctionType(this, node, span);
  }
  convertCallableToHookType(node: OxcCallableSignature): RawNode {
    return convertCallableToHookType(this, node);
  }
  convertFlowComponentType(node: OxcFlowComponentType): RawNode {
    return convertFlowComponentType(this, node);
  }
  detectPropertyVariance(
    node: OxcSpan,
    scanFrom: number,
    keyStart: number,
    isReadonly: boolean,
    isWriteonly: boolean,
  ): RawNode | null {
    return detectPropertyVariance(
      this,
      node,
      scanFrom,
      keyStart,
      isReadonly,
      isWriteonly,
    );
  }
  convertComputedKeyToFlowType(node: OxcNode): RawNode {
    return convertComputedKeyToFlowType(this, node);
  }
  convertObjectTypeFromMembers(
    members: ReadonlyArray<OxcNode>,
    container: OxcSpan,
    exact: boolean,
    inexact: boolean,
  ): RawNode {
    return convertObjectTypeFromMembers(
      this,
      members,
      container,
      exact,
      inexact,
    );
  }
  convertTSIndexSignature(member: OxcTSIndexSignature): RawNode {
    return convertTSIndexSignature(this, member);
  }
  convertFlowObjectTypeIndexer(member: OxcFlowObjectTypeIndexer): RawNode {
    return convertFlowObjectTypeIndexer(this, member);
  }
  convertVariableDeclaration(
    node: OxcVariableDeclaration,
    inDeclareExport: boolean,
  ): RawNode {
    return convertVariableDeclaration(this, node, inDeclareExport);
  }
  convertFunction(node: OxcFunctionLike): RawNode {
    return convertFunction(this, node);
  }
  convertTSDeclareFunction(
    node: OxcFunctionLike,
    inDeclareExport: boolean,
  ): RawNode {
    return convertTSDeclareFunction(this, node, inDeclareExport);
  }
  convertFlowDeclareFunction(
    node: OxcFlowDeclareFunction,
    inDeclareExport: boolean,
  ): RawNode {
    return convertFlowDeclareFunction(this, node, inDeclareExport);
  }
  convertFlowHookDeclaration(
    node: OxcFunctionLike,
    inExplicitDeclareExport: boolean,
  ): RawNode {
    return convertFlowHookDeclaration(this, node, inExplicitDeclareExport);
  }
  convertFlowComponentDeclaration(
    node: OxcFlowComponentDeclaration,
    forceDeclare: boolean,
  ): RawNode {
    return convertFlowComponentDeclaration(this, node, forceDeclare);
  }
  convertClass(
    node: OxcClassBase,
    inDeclareExport: boolean,
    allowAmbient?: boolean,
  ): RawNode {
    return convertClass(this, node, inDeclareExport, allowAmbient);
  }
  convertFlowDeclareClass(
    node: OxcFlowDeclareClass,
    forceImplicit: boolean,
  ): RawNode {
    return convertFlowDeclareClass(this, node, forceImplicit);
  }
  convertClassElement(member: OxcNode): RawNode {
    return convertClassElement(this, member);
  }
  convertParameterProperty(node: OxcTSParameterProperty): RawNode {
    return convertParameterProperty(this, node);
  }
  convertRecordDeclaration(node: OxcClassBase): RawNode {
    return convertRecordDeclaration(this, node);
  }
  convertEnumDeclaration(
    node: OxcTSEnumDeclaration,
    forceDeclare: boolean,
  ): RawNode {
    return convertEnumDeclaration(this, node, forceDeclare);
  }
  convertTypeAliasDeclaration(
    node: OxcTSTypeAliasDeclaration,
    inDeclareExport: boolean,
  ): RawNode {
    return convertTypeAliasDeclaration(this, node, inDeclareExport);
  }
  convertOpaqueTypeDeclaration(
    node: OxcFlowOpaqueTypeDeclaration,
    forceDeclare: boolean,
  ): RawNode {
    return convertOpaqueTypeDeclaration(this, node, forceDeclare);
  }
  convertInterfaceDeclaration(
    node: OxcTSInterfaceDeclaration,
    inDeclareExport: boolean,
  ): RawNode {
    return convertInterfaceDeclaration(this, node, inDeclareExport);
  }
  convertModuleDeclaration(
    node: OxcTSModuleDeclaration,
    inDeclareExport?: boolean,
  ): RawNode {
    return convertModuleDeclaration(this, node, inDeclareExport);
  }
  convertImportDeclaration(node: OxcImportDeclaration): RawNode {
    return convertImportDeclaration(this, node);
  }
  convertImportEqualsDeclaration(
    node: OxcTSImportEqualsDeclaration,
    isExport: boolean,
    outerSpan?: OxcSpan,
  ): RawNode {
    return convertImportEqualsDeclaration(this, node, isExport, outerSpan);
  }
  convertExportNamedDeclaration(node: OxcExportNamedDeclaration): RawNode {
    return convertExportNamedDeclaration(this, node);
  }
  convertExportDefaultDeclaration(node: OxcExportDefaultDeclaration): RawNode {
    return convertExportDefaultDeclaration(this, node);
  }
  convertExportAllDeclaration(node: OxcExportAllDeclaration): RawNode {
    return convertExportAllDeclaration(this, node);
  }
  convertMatchCase(
    node: OxcFlowMatchExpressionCase | OxcFlowMatchStatementCase,
    caseType: 'MatchExpressionCase' | 'MatchStatementCase',
  ): RawNode {
    return convertMatchCase(this, node, caseType);
  }
  convertMatchPattern(node: OxcNode): RawNode {
    return convertMatchPattern(this, node);
  }
}

export function convertOxcProgramToFlowESTree(
  program: OxcProgram,
  sourceText: string,
  options?: ParserOptions,
): Program {
  const converter = new OxcToFlowESTreeConverter(
    sourceText,
    options?.sourceFilename,
  );
  return converter.convertProgram(program);
}
