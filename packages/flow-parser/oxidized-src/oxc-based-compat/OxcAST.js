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
  AssignmentOperator,
  BinaryOperator,
  DocblockDirectives,
  LogicalOperator,
  Position,
  Range,
  TSAccessibility,
  UnaryOperator,
  UpdateOperator,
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

// ---------- Statements ----------

export interface OxcExpressionStatement extends OxcSpan {
  readonly type: 'ExpressionStatement';
  readonly expression: OxcNode;
  readonly directive?: string | null;
}

export interface OxcBlockStatement extends OxcSpan {
  readonly type: 'BlockStatement';
  readonly body: ReadonlyArray<OxcNode>;
}

export interface OxcStaticBlock extends OxcSpan {
  readonly type: 'StaticBlock';
  readonly body: ReadonlyArray<OxcNode>;
}

export interface OxcIfStatement extends OxcSpan {
  readonly type: 'IfStatement';
  readonly test: OxcNode;
  readonly consequent: OxcNode;
  readonly alternate: OxcNode | null;
}

export interface OxcLabeledStatement extends OxcSpan {
  readonly type: 'LabeledStatement';
  readonly label: OxcIdentifier;
  readonly body: OxcNode;
}

export interface OxcBreakStatement extends OxcSpan {
  readonly type: 'BreakStatement';
  readonly label: OxcIdentifier | null;
}

export interface OxcContinueStatement extends OxcSpan {
  readonly type: 'ContinueStatement';
  readonly label: OxcIdentifier | null;
}

export interface OxcWithStatement extends OxcSpan {
  readonly type: 'WithStatement';
  readonly object: OxcNode;
  readonly body: OxcNode;
}

export interface OxcSwitchStatement extends OxcSpan {
  readonly type: 'SwitchStatement';
  readonly discriminant: OxcNode;
  readonly cases: ReadonlyArray<OxcSwitchCase>;
}

export interface OxcSwitchCase extends OxcSpan {
  readonly type: 'SwitchCase';
  readonly test: OxcNode | null;
  readonly consequent: ReadonlyArray<OxcNode>;
}

export interface OxcReturnStatement extends OxcSpan {
  readonly type: 'ReturnStatement';
  readonly argument: OxcNode | null;
}

export interface OxcThrowStatement extends OxcSpan {
  readonly type: 'ThrowStatement';
  readonly argument: OxcNode;
}

export interface OxcTryStatement extends OxcSpan {
  readonly type: 'TryStatement';
  readonly block: OxcBlockStatement;
  readonly handler: OxcCatchClause | null;
  readonly finalizer: OxcBlockStatement | null;
}

export interface OxcCatchClause extends OxcSpan {
  readonly type: 'CatchClause';
  readonly param: OxcNode | null;
  readonly body: OxcBlockStatement;
}

export interface OxcWhileStatement extends OxcSpan {
  readonly type: 'WhileStatement';
  readonly test: OxcNode;
  readonly body: OxcNode;
}

export interface OxcDoWhileStatement extends OxcSpan {
  readonly type: 'DoWhileStatement';
  readonly body: OxcNode;
  readonly test: OxcNode;
}

export interface OxcForStatement extends OxcSpan {
  readonly type: 'ForStatement';
  readonly init: OxcNode | null;
  readonly test: OxcNode | null;
  readonly update: OxcNode | null;
  readonly body: OxcNode;
}

export interface OxcForInStatement extends OxcSpan {
  readonly type: 'ForInStatement';
  readonly left: OxcNode;
  readonly right: OxcNode;
  readonly body: OxcNode;
}

export interface OxcForOfStatement extends OxcSpan {
  readonly type: 'ForOfStatement';
  readonly await: boolean;
  readonly left: OxcNode;
  readonly right: OxcNode;
  readonly body: OxcNode;
}

export interface OxcVariableDeclaration extends OxcSpan {
  readonly type: 'VariableDeclaration';
  readonly kind: 'var' | 'let' | 'const' | 'using' | 'await using';
  readonly declarations: ReadonlyArray<OxcVariableDeclarator>;
  readonly declare?: boolean;
}

export interface OxcVariableDeclarator extends OxcSpan {
  readonly type: 'VariableDeclarator';
  readonly id: OxcNode;
  readonly init: OxcNode | null;
  readonly definite?: boolean;
}

// ---------- Expressions ----------

export interface OxcArrayExpression extends OxcSpan {
  readonly type: 'ArrayExpression';
  readonly elements: ReadonlyArray<OxcNode | null>;
}

export interface OxcObjectExpression extends OxcSpan {
  readonly type: 'ObjectExpression';
  readonly properties: ReadonlyArray<OxcNode>;
}

export interface OxcProperty extends OxcSpan {
  readonly type: 'Property';
  readonly kind: 'init' | 'get' | 'set';
  readonly key: OxcNode;
  readonly value: OxcNode;
  readonly method: boolean;
  readonly shorthand: boolean;
  readonly computed: boolean;
  readonly optional?: boolean;
}

export interface OxcSpreadElement extends OxcSpan {
  readonly type: 'SpreadElement';
  readonly argument: OxcNode;
}

export interface OxcSequenceExpression extends OxcSpan {
  readonly type: 'SequenceExpression';
  readonly expressions: ReadonlyArray<OxcNode>;
}

export interface OxcUnaryExpression extends OxcSpan {
  readonly type: 'UnaryExpression';
  readonly operator: UnaryOperator;
  readonly argument: OxcNode;
  readonly prefix: true;
}

export interface OxcBinaryExpression extends OxcSpan {
  readonly type: 'BinaryExpression';
  readonly left: OxcNode;
  readonly right: OxcNode;
  readonly operator: BinaryOperator;
}

export interface OxcLogicalExpression extends OxcSpan {
  readonly type: 'LogicalExpression';
  readonly left: OxcNode;
  readonly right: OxcNode;
  readonly operator: LogicalOperator;
}

export interface OxcConditionalExpression extends OxcSpan {
  readonly type: 'ConditionalExpression';
  readonly test: OxcNode;
  readonly consequent: OxcNode;
  readonly alternate: OxcNode;
}

export interface OxcUpdateExpression extends OxcSpan {
  readonly type: 'UpdateExpression';
  readonly operator: UpdateOperator;
  readonly argument: OxcNode;
  readonly prefix: boolean;
}

export interface OxcAssignmentExpression extends OxcSpan {
  readonly type: 'AssignmentExpression';
  readonly operator: AssignmentOperator;
  readonly left: OxcNode;
  readonly right: OxcNode;
}

export interface OxcMemberExpression extends OxcSpan {
  readonly type: 'MemberExpression';
  readonly object: OxcNode;
  readonly property: OxcNode;
  readonly computed: boolean;
  readonly optional: boolean;
}

export interface OxcCallExpression extends OxcSpan {
  readonly type: 'CallExpression';
  readonly callee: OxcNode;
  readonly typeArguments?: OxcTSTypeParameterInstantiation | null;
  readonly arguments: ReadonlyArray<OxcNode>;
  readonly optional: boolean;
}

export interface OxcNewExpression extends OxcSpan {
  readonly type: 'NewExpression';
  readonly callee: OxcNode;
  readonly typeArguments?: OxcTSTypeParameterInstantiation | null;
  readonly arguments: ReadonlyArray<OxcNode>;
}

export interface OxcChainExpression extends OxcSpan {
  readonly type: 'ChainExpression';
  readonly expression: OxcNode;
}

export interface OxcYieldExpression extends OxcSpan {
  readonly type: 'YieldExpression';
  readonly delegate: boolean;
  readonly argument: OxcNode | null;
}

export interface OxcAwaitExpression extends OxcSpan {
  readonly type: 'AwaitExpression';
  readonly argument: OxcNode;
}

export interface OxcMetaProperty extends OxcSpan {
  readonly type: 'MetaProperty';
  readonly meta: OxcIdentifier;
  readonly property: OxcIdentifier;
}

export interface OxcTaggedTemplateExpression extends OxcSpan {
  readonly type: 'TaggedTemplateExpression';
  readonly tag: OxcNode;
  readonly typeArguments?: OxcTSTypeParameterInstantiation | null;
  readonly quasi: OxcTemplateLiteral;
}

export interface OxcTemplateLiteral extends OxcSpan {
  readonly type: 'TemplateLiteral';
  readonly quasis: ReadonlyArray<OxcTemplateElement>;
  readonly expressions: ReadonlyArray<OxcNode>;
}

export interface OxcParenthesizedExpression extends OxcSpan {
  readonly type: 'ParenthesizedExpression';
  readonly expression: OxcNode;
}

export interface OxcImportExpression extends OxcSpan {
  readonly type: 'ImportExpression';
  readonly source: OxcNode;
  readonly options: OxcNode | null;
  readonly phase: 'source' | 'defer' | null;
}

export interface OxcV8IntrinsicExpression extends OxcSpan {
  readonly type: 'V8IntrinsicExpression';
  readonly name: OxcIdentifier;
  readonly arguments: ReadonlyArray<OxcNode>;
}

export interface OxcFlowTypeCastExpression extends OxcSpan {
  readonly type: 'FlowTypeCastExpression';
  readonly expression: OxcNode;
  readonly typeAnnotation: OxcTSTypeAnnotation;
}

export interface OxcTSAsExpression extends OxcSpan {
  readonly type: 'TSAsExpression';
  readonly expression: OxcNode;
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSSatisfiesExpression extends OxcSpan {
  readonly type: 'TSSatisfiesExpression';
  readonly expression: OxcNode;
  readonly typeAnnotation: OxcNode;
}

export interface OxcTSTypeAssertion extends OxcSpan {
  readonly type: 'TSTypeAssertion';
  readonly typeAnnotation: OxcNode;
  readonly expression: OxcNode;
}

export interface OxcTSNonNullExpression extends OxcSpan {
  readonly type: 'TSNonNullExpression';
  readonly expression: OxcNode;
}

export interface OxcTSInstantiationExpression extends OxcSpan {
  readonly type: 'TSInstantiationExpression';
  readonly expression: OxcNode;
  readonly typeArguments: OxcTSTypeParameterInstantiation;
}

export type OxcFlowRecordExpression = Readonly<{
  type: 'FlowRecordExpression',
  start: number,
  end: number,
  range: Range,
  loc: OxcSourceLocation,
  constructor: OxcNode,
  typeArguments: OxcTSTypeParameterInstantiation | null,
  properties: OxcObjectExpression,
}>;

// ---------- Patterns ----------

export interface OxcObjectPattern extends OxcSpan {
  readonly type: 'ObjectPattern';
  readonly decorators?: ReadonlyArray<OxcDecorator>;
  readonly properties: ReadonlyArray<OxcNode>;
  readonly optional?: boolean;
  readonly typeAnnotation?: OxcTSTypeAnnotation | null;
}

export interface OxcArrayPattern extends OxcSpan {
  readonly type: 'ArrayPattern';
  readonly decorators?: ReadonlyArray<OxcDecorator>;
  readonly elements: ReadonlyArray<OxcNode | null>;
  readonly optional?: boolean;
  readonly typeAnnotation?: OxcTSTypeAnnotation | null;
}

export interface OxcRestElement extends OxcSpan {
  readonly type: 'RestElement';
  readonly decorators?: ReadonlyArray<OxcDecorator>;
  readonly argument: OxcNode;
  readonly optional?: boolean;
  readonly typeAnnotation?: OxcTSTypeAnnotation | null;
}

export interface OxcAssignmentPattern extends OxcSpan {
  readonly type: 'AssignmentPattern';
  readonly decorators?: ReadonlyArray<OxcDecorator>;
  readonly left: OxcNode;
  readonly right: OxcNode;
  readonly optional?: boolean;
  readonly typeAnnotation?: OxcTSTypeAnnotation | null;
}

export interface OxcTSParameterProperty extends OxcSpan {
  readonly type: 'TSParameterProperty';
  readonly decorators: ReadonlyArray<OxcDecorator>;
  readonly accessibility: TSAccessibility | null;
  readonly readonly: boolean;
  readonly static: boolean;
  readonly parameter: OxcIdentifier | OxcAssignmentPattern;
}

// ---------- JSX ----------

export interface OxcJSXElement extends OxcSpan {
  readonly type: 'JSXElement';
  readonly openingElement: OxcJSXOpeningElement;
  readonly children: ReadonlyArray<OxcNode>;
  readonly closingElement: OxcJSXClosingElement | null;
}

export interface OxcJSXOpeningElement extends OxcSpan {
  readonly type: 'JSXOpeningElement';
  readonly name: OxcNode;
  readonly typeArguments?: OxcTSTypeParameterInstantiation | null;
  readonly attributes: ReadonlyArray<OxcNode>;
  readonly selfClosing: boolean;
}

export interface OxcJSXClosingElement extends OxcSpan {
  readonly type: 'JSXClosingElement';
  readonly name: OxcNode;
}

export interface OxcJSXFragment extends OxcSpan {
  readonly type: 'JSXFragment';
  readonly openingFragment: OxcJSXOpeningFragment;
  readonly children: ReadonlyArray<OxcNode>;
  readonly closingFragment: OxcJSXClosingFragment;
}

export interface OxcJSXOpeningFragment extends OxcSpan {
  readonly type: 'JSXOpeningFragment';
}

export interface OxcJSXClosingFragment extends OxcSpan {
  readonly type: 'JSXClosingFragment';
}

export interface OxcJSXAttribute extends OxcSpan {
  readonly type: 'JSXAttribute';
  readonly name: OxcNode;
  readonly value: OxcNode | null;
}

export interface OxcJSXSpreadAttribute extends OxcSpan {
  readonly type: 'JSXSpreadAttribute';
  readonly argument: OxcNode;
}

export interface OxcJSXExpressionContainer extends OxcSpan {
  readonly type: 'JSXExpressionContainer';
  readonly expression: OxcNode;
}

export interface OxcJSXEmptyExpression extends OxcSpan {
  readonly type: 'JSXEmptyExpression';
}

export interface OxcJSXSpreadChild extends OxcSpan {
  readonly type: 'JSXSpreadChild';
  readonly expression: OxcNode;
}

export interface OxcJSXText extends OxcSpan {
  readonly type: 'JSXText';
  readonly value: string;
  readonly raw: string | null;
}

export interface OxcJSXMemberExpression extends OxcSpan {
  readonly type: 'JSXMemberExpression';
  readonly object: OxcNode;
  readonly property: OxcJSXIdentifier;
}

export interface OxcJSXNamespacedName extends OxcSpan {
  readonly type: 'JSXNamespacedName';
  readonly namespace: OxcJSXIdentifier;
  readonly name: OxcJSXIdentifier;
}

export interface OxcJSXIdentifier extends OxcSpan {
  readonly type: 'JSXIdentifier';
  readonly name: string;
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
  | OxcExpressionStatement
  | OxcBlockStatement
  | OxcStaticBlock
  | OxcIfStatement
  | OxcLabeledStatement
  | OxcBreakStatement
  | OxcContinueStatement
  | OxcWithStatement
  | OxcSwitchStatement
  | OxcSwitchCase
  | OxcReturnStatement
  | OxcThrowStatement
  | OxcTryStatement
  | OxcCatchClause
  | OxcWhileStatement
  | OxcDoWhileStatement
  | OxcForStatement
  | OxcForInStatement
  | OxcForOfStatement
  | OxcVariableDeclaration
  | OxcVariableDeclarator
  | OxcArrayExpression
  | OxcObjectExpression
  | OxcProperty
  | OxcSpreadElement
  | OxcSequenceExpression
  | OxcUnaryExpression
  | OxcBinaryExpression
  | OxcLogicalExpression
  | OxcConditionalExpression
  | OxcUpdateExpression
  | OxcAssignmentExpression
  | OxcMemberExpression
  | OxcCallExpression
  | OxcNewExpression
  | OxcChainExpression
  | OxcYieldExpression
  | OxcAwaitExpression
  | OxcMetaProperty
  | OxcTaggedTemplateExpression
  | OxcTemplateLiteral
  | OxcParenthesizedExpression
  | OxcImportExpression
  | OxcV8IntrinsicExpression
  | OxcFlowTypeCastExpression
  | OxcTSAsExpression
  | OxcTSSatisfiesExpression
  | OxcTSTypeAssertion
  | OxcTSNonNullExpression
  | OxcTSInstantiationExpression
  | OxcFlowRecordExpression
  | OxcObjectPattern
  | OxcArrayPattern
  | OxcRestElement
  | OxcAssignmentPattern
  | OxcTSParameterProperty
  | OxcJSXElement
  | OxcJSXOpeningElement
  | OxcJSXClosingElement
  | OxcJSXFragment
  | OxcJSXOpeningFragment
  | OxcJSXClosingFragment
  | OxcJSXAttribute
  | OxcJSXSpreadAttribute
  | OxcJSXExpressionContainer
  | OxcJSXEmptyExpression
  | OxcJSXSpreadChild
  | OxcJSXText
  | OxcJSXMemberExpression
  | OxcJSXNamespacedName
  | OxcJSXIdentifier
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
