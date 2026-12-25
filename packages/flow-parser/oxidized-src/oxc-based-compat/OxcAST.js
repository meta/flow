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
  DocblockDirectives,
  Position,
  Range,
  TSAccessibility,
} from 'flow-estree';
import type {ParserOptions} from '../ParserOptions';
import type {BabelFile} from '../babel/BabelAST';

export type OxcSourceLocation = Readonly<{
  source?: string | null,
  start: Position,
  end: Position,
}>;

export interface OxcSpan {
  readonly start: number;
  readonly end: number;
  readonly range: Range;
  readonly loc: OxcSourceLocation;
}

export interface OxcBlockComment extends OxcSpan {
  readonly type: 'Block';
  readonly value: string;
}

export interface OxcLineComment extends OxcSpan {
  readonly type: 'Line';
  readonly value: string;
}

export type OxcComment = OxcBlockComment | OxcLineComment;

export interface OxcInterpreterDirective extends OxcSpan {
  readonly type: 'InterpreterDirective';
  readonly value: string;
}

export type OxcTokenType =
  | 'Boolean'
  | 'Identifier'
  | 'Keyword'
  | 'Null'
  | 'Numeric'
  | 'BigInt'
  | 'Punctuator'
  | 'String'
  | 'RegularExpression'
  | 'Template'
  | 'JSXText';

export interface OxcToken extends OxcSpan {
  readonly type: OxcTokenType;
  readonly value: string;
  readonly regex?: Readonly<{pattern: string, flags: string}>;
}

export type OxcDocblockMetadata = Readonly<{
  directives: DocblockDirectives,
  comment: OxcBlockComment,
}>;

export type OxcParserError = Readonly<{
  loc: OxcSourceLocation,
  message: string,
  range: Range,
}>;

export interface OxcProgram extends OxcSpan {
  readonly type: 'Program';
  readonly body: ReadonlyArray<OxcNode>;
  readonly sourceType: 'script' | 'module';
  readonly interpreter: OxcInterpreterDirective | null;
  readonly comments: ReadonlyArray<OxcComment>;
  readonly tokens?: ReadonlyArray<OxcToken>;
  readonly errors?: ReadonlyArray<OxcParserError>;
  readonly docblock: OxcDocblockMetadata | null;
}

// ---------- Primitives & Identifiers ----------

export interface OxcLiteral extends OxcSpan {
  readonly type: 'Literal';
  readonly value: string | number | boolean | bigint | RegExp | null;
  readonly raw?: string | null;
  readonly bigint?: string;
  readonly regex?: Readonly<{pattern: string, flags: string}>;
}

export interface OxcIdentifier extends OxcSpan {
  readonly type: 'Identifier';
  readonly name: string;
  readonly optional?: boolean;
  readonly typeAnnotation?: OxcTSTypeAnnotation | null;
  readonly decorators?: ReadonlyArray<OxcDecorator>;
}

export interface OxcPrivateIdentifier extends OxcSpan {
  readonly type: 'PrivateIdentifier';
  readonly name: string;
}

export interface OxcThisExpression extends OxcSpan {
  readonly type: 'ThisExpression';
}

export interface OxcSuper extends OxcSpan {
  readonly type: 'Super';
}

export interface OxcEmptyStatement extends OxcSpan {
  readonly type: 'EmptyStatement';
}

export interface OxcDebuggerStatement extends OxcSpan {
  readonly type: 'DebuggerStatement';
}

export interface OxcDecorator extends OxcSpan {
  readonly type: 'Decorator';
  readonly expression: OxcNode;
}

export interface OxcTemplateElement extends OxcSpan {
  readonly type: 'TemplateElement';
  readonly value: Readonly<{raw: string, cooked: string | null}>;
  readonly tail: boolean;
}

// ---------- Types ----------

export interface OxcTSTypeAnnotation extends OxcSpan {
  readonly type: 'TSTypeAnnotation';
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSTypeParameterDeclaration extends OxcSpan {
  readonly type: 'TSTypeParameterDeclaration';
  readonly params: ReadonlyArray<OxcTSTypeParameter>;
}

export interface OxcTSTypeParameter extends OxcSpan {
  readonly type: 'TSTypeParameter';
  readonly name: OxcIdentifier;
  readonly constraint: OxcNode | null;
  readonly default: OxcNode | null;
  readonly in: boolean;
  readonly out: boolean;
  readonly const: boolean;
}

export interface OxcTSTypeParameterInstantiation extends OxcSpan {
  readonly type: 'TSTypeParameterInstantiation';
  readonly params: ReadonlyArray<OxcNode>;
}

export interface OxcTSTypeAliasDeclaration extends OxcSpan {
  readonly type: 'TSTypeAliasDeclaration';
  readonly id: OxcIdentifier;
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly typeAnnotation: OxcNode;
  readonly declare: boolean;
}

export interface OxcTSInterfaceDeclaration extends OxcSpan {
  readonly type: 'TSInterfaceDeclaration';
  readonly id: OxcIdentifier;
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly extends: ReadonlyArray<OxcTSInterfaceHeritage>;
  readonly body: OxcTSInterfaceBody;
  readonly declare: boolean;
}

export interface OxcTSInterfaceBody extends OxcSpan {
  readonly type: 'TSInterfaceBody';
  readonly body: ReadonlyArray<OxcNode>;
}

export interface OxcTSInterfaceHeritage extends OxcSpan {
  readonly type: 'TSInterfaceHeritage';
  readonly expression: OxcNode;
  readonly typeArguments: OxcTSTypeParameterInstantiation | null;
}

export interface OxcTSClassImplements extends OxcSpan {
  readonly type: 'TSClassImplements';
  readonly expression: OxcNode;
  readonly typeArguments: OxcTSTypeParameterInstantiation | null;
}

export interface OxcTSPropertySignature extends OxcSpan {
  readonly type: 'TSPropertySignature';
  readonly computed: boolean;
  readonly optional: boolean;
  readonly readonly: boolean;
  readonly key: OxcNode;
  readonly typeAnnotation: OxcTSTypeAnnotation | null;
  readonly static: boolean;
}

export interface OxcTSMethodSignature extends OxcSpan {
  readonly type: 'TSMethodSignature';
  readonly key: OxcNode;
  readonly computed: boolean;
  readonly optional: boolean;
  readonly kind: 'method' | 'get' | 'set';
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly params: ReadonlyArray<OxcNode>;
  readonly returnType: OxcTSTypeAnnotation | null;
  readonly static: boolean;
}

export interface OxcTSIndexSignature extends OxcSpan {
  readonly type: 'TSIndexSignature';
  readonly parameters: ReadonlyArray<OxcIdentifier>;
  readonly typeAnnotation: OxcTSTypeAnnotation;
  readonly readonly: boolean;
  readonly static: boolean;
}

export interface OxcTSCallSignatureDeclaration extends OxcSpan {
  readonly type: 'TSCallSignatureDeclaration';
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly params: ReadonlyArray<OxcNode>;
  readonly returnType: OxcTSTypeAnnotation | null;
}

export interface OxcTSConstructSignatureDeclaration extends OxcSpan {
  readonly type: 'TSConstructSignatureDeclaration';
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly params: ReadonlyArray<OxcNode>;
  readonly returnType: OxcTSTypeAnnotation | null;
}

export interface OxcTSKeywordType extends OxcSpan {
  readonly type:
    | 'TSAnyKeyword'
    | 'TSBigIntKeyword'
    | 'TSBooleanKeyword'
    | 'TSIntrinsicKeyword'
    | 'TSNeverKeyword'
    | 'TSNullKeyword'
    | 'TSNumberKeyword'
    | 'TSObjectKeyword'
    | 'TSStringKeyword'
    | 'TSSymbolKeyword'
    | 'TSThisType'
    | 'TSUndefinedKeyword'
    | 'TSUnknownKeyword'
    | 'TSVoidKeyword'
    | 'TSJSDocUnknownType'
    | 'FlowMixedKeyword'
    | 'FlowEmptyKeyword'
    | 'FlowExistsType'
    | 'FlowImplicitTypeArgument';
}

export interface OxcTSLiteralType extends OxcSpan {
  readonly type: 'TSLiteralType';
  readonly literal: OxcNode;
}

export interface OxcTSConditionalType extends OxcSpan {
  readonly type: 'TSConditionalType';
  readonly checkType: OxcNode;
  readonly extendsType: OxcNode;
  readonly trueType: OxcNode;
  readonly falseType: OxcNode;
}

export interface OxcTSUnionType extends OxcSpan {
  readonly type: 'TSUnionType';
  readonly types: ReadonlyArray<OxcNode>;
}

export interface OxcTSIntersectionType extends OxcSpan {
  readonly type: 'TSIntersectionType';
  readonly types: ReadonlyArray<OxcNode>;
}

export interface OxcTSParenthesizedType extends OxcSpan {
  readonly type: 'TSParenthesizedType';
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSTypeOperator extends OxcSpan {
  readonly type: 'TSTypeOperator';
  readonly operator: 'keyof' | 'unique' | 'readonly';
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSArrayType extends OxcSpan {
  readonly type: 'TSArrayType';
  readonly elementType: OxcNode;
}

export interface OxcTSIndexedAccessType extends OxcSpan {
  readonly type: 'TSIndexedAccessType';
  readonly objectType: OxcNode;
  readonly indexType: OxcNode;
}

export interface OxcFlowOptionalIndexedAccessType extends OxcSpan {
  readonly type: 'FlowOptionalIndexedAccessType';
  readonly objectType: OxcNode;
  readonly indexType: OxcNode;
  readonly optional: boolean;
}

export interface OxcTSTupleType extends OxcSpan {
  readonly type: 'TSTupleType';
  readonly elementTypes: ReadonlyArray<OxcNode>;
}

export interface OxcTSNamedTupleMember extends OxcSpan {
  readonly type: 'TSNamedTupleMember';
  readonly label: OxcIdentifier;
  readonly elementType: OxcNode;
  readonly optional: boolean;
}

export interface OxcTSOptionalType extends OxcSpan {
  readonly type: 'TSOptionalType';
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSRestType extends OxcSpan {
  readonly type: 'TSRestType';
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSTypeReference extends OxcSpan {
  readonly type: 'TSTypeReference';
  readonly typeName: OxcNode;
  readonly typeArguments: OxcTSTypeParameterInstantiation | null;
}

export interface OxcTSQualifiedName extends OxcSpan {
  readonly type: 'TSQualifiedName';
  readonly left: OxcNode;
  readonly right: OxcIdentifier;
}

export interface OxcTSTypePredicate extends OxcSpan {
  readonly type: 'TSTypePredicate';
  readonly parameterName: OxcIdentifier | OxcTSKeywordType;
  readonly asserts: boolean;
  readonly typeAnnotation: OxcTSTypeAnnotation | null;
}

export interface OxcTSTypeLiteral extends OxcSpan {
  readonly type: 'TSTypeLiteral';
  readonly members: ReadonlyArray<OxcNode>;
}

export interface OxcTSInferType extends OxcSpan {
  readonly type: 'TSInferType';
  readonly typeParameter: OxcTSTypeParameter;
}

export interface OxcTSTypeQuery extends OxcSpan {
  readonly type: 'TSTypeQuery';
  readonly exprName: OxcNode;
  readonly typeArguments: OxcTSTypeParameterInstantiation | null;
}

export interface OxcTSImportType extends OxcSpan {
  readonly type: 'TSImportType';
  readonly source: OxcLiteral;
  readonly options: OxcNode | null;
  readonly qualifier: OxcNode | null;
  readonly typeArguments: OxcTSTypeParameterInstantiation | null;
}

export interface OxcTSFunctionType extends OxcSpan {
  readonly type: 'TSFunctionType';
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly params: ReadonlyArray<OxcNode>;
  readonly returnType: OxcTSTypeAnnotation;
}

export interface OxcTSConstructorType extends OxcSpan {
  readonly type: 'TSConstructorType';
  readonly abstract: boolean;
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly params: ReadonlyArray<OxcNode>;
  readonly returnType: OxcTSTypeAnnotation;
}

export interface OxcTSMappedType extends OxcSpan {
  readonly type: 'TSMappedType';
  readonly key: OxcIdentifier;
  readonly constraint: OxcNode;
  readonly nameType: OxcNode | null;
  readonly typeAnnotation: OxcNode | null;
  readonly optional: true | '+' | '-' | false;
  readonly readonly: true | '+' | '-' | null;
}

export interface OxcTSTemplateLiteralType extends OxcSpan {
  readonly type: 'TSTemplateLiteralType';
  readonly quasis: ReadonlyArray<OxcTemplateElement>;
  readonly types: ReadonlyArray<OxcNode>;
}

export interface OxcTSJSDocNullableType extends OxcSpan {
  readonly type: 'TSJSDocNullableType';
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSJSDocNonNullableType extends OxcSpan {
  readonly type: 'TSJSDocNonNullableType';
  readonly typeAnnotation: OxcNode;
}

export interface OxcFlowNullableType extends OxcSpan {
  readonly type: 'FlowNullableType';
  readonly typeAnnotation: OxcNode;
}

export interface OxcFlowFunctionType extends OxcSpan {
  readonly type: 'FlowFunctionType';
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly thisParam: OxcIdentifier | null;
  readonly params: ReadonlyArray<OxcFlowFunctionTypeParameter>;
  readonly rest: OxcFlowFunctionTypeParameter | null;
  readonly returnType: OxcNode;
  readonly hook: boolean;
}

export interface OxcFlowFunctionTypeParameter extends OxcSpan {
  readonly type: 'FlowFunctionTypeParameter';
  readonly name: OxcIdentifier | null;
  readonly typeAnnotation: OxcNode;
  readonly optional: boolean;
}

export interface OxcFlowComponentTypeParameter extends OxcSpan {
  readonly type: 'FlowComponentTypeParameter';
  readonly name: OxcIdentifier | OxcLiteral;
  readonly typeAnnotation: OxcNode;
  readonly optional: boolean;
}

export interface OxcFlowComponentTypeRestParameter extends OxcSpan {
  readonly type: 'FlowComponentTypeRestParameter';
  readonly argument: OxcIdentifier | null;
  readonly typeAnnotation: OxcNode;
  readonly optional: boolean;
}

export interface OxcFlowComponentType extends OxcSpan {
  readonly type: 'FlowComponentType';
  readonly typeParameters: OxcTSTypeParameterDeclaration | null;
  readonly params: ReadonlyArray<OxcFlowComponentTypeParameter>;
  readonly rest: OxcFlowComponentTypeRestParameter | null;
  readonly renders: OxcFlowRendersType | null;
}

export interface OxcFlowRendersType extends OxcSpan {
  readonly type: 'FlowRendersType';
  readonly operator: 'normal' | 'maybe' | 'star';
  readonly typeAnnotation: OxcNode;
}

export interface OxcFlowObjectType extends OxcSpan {
  readonly type: 'FlowObjectType';
  readonly exact: boolean;
  readonly inexact: boolean;
  readonly members: ReadonlyArray<OxcNode>;
}

export interface OxcFlowInterfaceType extends OxcSpan {
  readonly type: 'FlowInterfaceType';
  readonly extends: ReadonlyArray<OxcTSInterfaceHeritage>;
  readonly body: OxcTSInterfaceBody;
}

export interface OxcFlowObjectTypeProperty extends OxcSpan {
  readonly type: 'FlowObjectTypeProperty';
  readonly key: OxcNode;
  readonly computed: boolean;
  readonly value: OxcNode | null;
  readonly kind: 'init' | 'get' | 'set';
  readonly optional: boolean;
  readonly method: boolean;
  readonly static: boolean;
  readonly proto: boolean;
  readonly readonly: boolean;
  readonly writeonly: boolean;
  readonly abstract: boolean;
  readonly override: boolean;
  readonly accessibility: TSAccessibility | null;
}

export interface OxcFlowObjectTypeSpreadProperty extends OxcSpan {
  readonly type: 'FlowObjectTypeSpreadProperty';
  readonly argument: OxcNode;
}

export interface OxcFlowObjectTypeIndexer extends OxcSpan {
  readonly type: 'FlowObjectTypeIndexer';
  readonly id: OxcIdentifier | null;
  readonly key: OxcNode;
  readonly value: OxcNode;
  readonly optional: boolean;
  readonly static: boolean;
  readonly readonly: boolean;
  readonly writeonly: boolean;
}

export interface OxcFlowObjectTypeCallProperty extends OxcSpan {
  readonly type: 'FlowObjectTypeCallProperty';
  readonly value: OxcFlowFunctionType;
  readonly static: boolean;
}

export interface OxcFlowObjectTypeInternalSlot extends OxcSpan {
  readonly type: 'FlowObjectTypeInternalSlot';
  readonly id: OxcIdentifier;
  readonly value: OxcNode;
  readonly optional: boolean;
  readonly static: boolean;
  readonly method: boolean;
}

export type OxcNode =
  | OxcProgram
  | OxcLiteral
  | OxcIdentifier
  | OxcPrivateIdentifier
  | OxcThisExpression
  | OxcSuper
  | OxcEmptyStatement
  | OxcDebuggerStatement
  | OxcDecorator
  | OxcTemplateElement
  | OxcTSTypeAnnotation
  | OxcTSTypeParameterDeclaration
  | OxcTSTypeParameter
  | OxcTSTypeParameterInstantiation
  | OxcTSTypeAliasDeclaration
  | OxcTSInterfaceDeclaration
  | OxcTSInterfaceBody
  | OxcTSInterfaceHeritage
  | OxcTSClassImplements
  | OxcTSPropertySignature
  | OxcTSMethodSignature
  | OxcTSIndexSignature
  | OxcTSCallSignatureDeclaration
  | OxcTSConstructSignatureDeclaration
  | OxcTSKeywordType
  | OxcTSLiteralType
  | OxcTSConditionalType
  | OxcTSUnionType
  | OxcTSIntersectionType
  | OxcTSParenthesizedType
  | OxcTSTypeOperator
  | OxcTSArrayType
  | OxcTSIndexedAccessType
  | OxcFlowOptionalIndexedAccessType
  | OxcTSTupleType
  | OxcTSNamedTupleMember
  | OxcTSOptionalType
  | OxcTSRestType
  | OxcTSTypeReference
  | OxcTSQualifiedName
  | OxcTSTypePredicate
  | OxcTSTypeLiteral
  | OxcTSInferType
  | OxcTSTypeQuery
  | OxcTSImportType
  | OxcTSFunctionType
  | OxcTSConstructorType
  | OxcTSMappedType
  | OxcTSTemplateLiteralType
  | OxcTSJSDocNullableType
  | OxcTSJSDocNonNullableType
  | OxcFlowNullableType
  | OxcFlowFunctionType
  | OxcFlowFunctionTypeParameter
  | OxcFlowComponentTypeParameter
  | OxcFlowComponentTypeRestParameter
  | OxcFlowComponentType
  | OxcFlowRendersType
  | OxcFlowObjectType
  | OxcFlowInterfaceType
  | OxcFlowObjectTypeProperty
  | OxcFlowObjectTypeSpreadProperty
  | OxcFlowObjectTypeIndexer
  | OxcFlowObjectTypeCallProperty
  | OxcFlowObjectTypeInternalSlot;

export type OxcBasedModule = Readonly<{
  parse: {
    (code: string, opts: Readonly<{...ParserOptions, babel: true}>): BabelFile,
    (
      code: string,
      opts?: Readonly<{...ParserOptions, babel?: false | void}>,
    ): OxcProgram,
    (code: string, opts?: ParserOptions): BabelFile | OxcProgram,
  },
}>;
