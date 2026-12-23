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
  ComponentTypeAnnotation,
  ComponentTypeParameter,
  DeclareClass,
  DeclareClassExtendsCall,
  DeclaredPredicate,
  DeclareExportDeclaration,
  DeclareComponent,
  DeclareFunction,
  DeclareHook,
  DeclareInterface,
  DeclareModule,
  DeclareModuleExports,
  DeclareNamespace,
  DeclareOpaqueType,
  DeclareTypeAlias,
  DeclareVariable,
  ESNode,
  FunctionTypeAnnotation,
  FunctionTypeParam,
  HookTypeAnnotation,
  GenericTypeAnnotation,
  Identifier,
  InterfaceDeclaration,
  ObjectTypeIndexer,
  ObjectTypeInternalSlot,
  ObjectTypePrivateField,
  ObjectTypeProperty,
  ObjectTypeMappedTypeProperty,
  OpaqueType,
  QualifiedTypeIdentifier,
  QualifiedTypeofIdentifier,
  TypeAlias,
  TupleTypeElement,
  TypeofTypeAnnotation,
  TypeParameter,
  TypePredicate,
} from 'flow-estree';
import type {Referencer} from './Referencer';

import {Visitor} from './Visitor';
import {
  ComponentNameDefinition,
  ClassNameDefinition,
  FunctionNameDefinition,
  HookNameDefinition,
  NamespaceNameDefinition,
  TypeDefinition,
  TypeParameterDefinition,
  VariableDefinition,
} from '../definition';

class TypeVisitor extends Visitor {
  readonly _referencer: Referencer;

  constructor(referencer: Referencer) {
    super(referencer);
    this._referencer = referencer;
  }

  static visit(referencer: Referencer, node: ESNode): void {
    const typeReferencer = new TypeVisitor(referencer);
    typeReferencer.visit(node);
  }

  ///////////////////
  // Visit helpers //
  ///////////////////

  createTypeDefinition(
    node:
      | DeclareTypeAlias
      | DeclareOpaqueType
      | DeclareInterface
      | TypeAlias
      | OpaqueType
      | InterfaceDeclaration,
  ): void {
    this._referencer
      .currentScope()
      .defineIdentifier(node.id, new TypeDefinition(node.id, node));
  }

  maybeCreateTypeScope(
    node:
      | ComponentTypeAnnotation
      | DeclareTypeAlias
      | DeclareOpaqueType
      | DeclareInterface
      | DeclareClass
      | DeclareComponent
      | FunctionTypeAnnotation
      | HookTypeAnnotation
      | TypeAlias
      | OpaqueType
      | InterfaceDeclaration,
  ): boolean {
    if (
      node.typeParameters &&
      node.typeParameters.params &&
      node.typeParameters.params.length !== 0
    ) {
      this._referencer.scopeManager.nestTypeScope(node);
      return true;
    }

    return false;
  }

  visitTypeAlias(node: DeclareTypeAlias | TypeAlias): void {
    this.createTypeDefinition(node);

    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visit(node.right);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  visitOpaqueType(node: DeclareOpaqueType | OpaqueType): void {
    this.createTypeDefinition(node);

    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visit(node.impltype);
    this.visit(node.supertype);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  visitInterfaceDeclaration(
    node: DeclareInterface | InterfaceDeclaration,
  ): void {
    this.createTypeDefinition(node);

    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visitArray(node.extends);
    this.visit(node.body);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  /////////////////////
  // Visit selectors //
  /////////////////////

  DeclareClass(node: DeclareClass): void {
    this._referencer
      .currentScope()
      .defineIdentifier(node.id, new ClassNameDefinition(node.id, node));

    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visitArray(node.extends);
    this.visitArray(node.implements);
    this.visitArray(node.mixins);
    this.visit(node.body);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  DeclareClassExtendsCall(node: DeclareClassExtendsCall): void {
    this.visit(node.callee);
    this.visit(node.argument);
  }

  DeclaredPredicate(_: DeclaredPredicate): void {
    // Declared predicates are complicated - they can technically reference external
    // **values** and they can also reference the function type parameters.
    // These are rarely written by hand, and only usually in type declaration code - so
    // we just ignore them for simplicity's sake.
  }

  DeclareExportDeclaration(node: DeclareExportDeclaration): void {
    if (node.declaration) {
      const declaration = node.declaration;
      this.visit(declaration);

      // `declare export` variables are to be considered used by default
      // non-`declare` exported names are handled natively by ESLint's rule
      // as this is flow-specific syntax, we just handle it here for portability
      for (const variable of this._referencer.scopeManager.getDeclaredVariables(
        declaration,
      )) {
        variable.eslintUsed = true;
      }
    } else {
      for (const specifier of node.specifiers) {
        if (specifier.type === 'ExportNamespaceSpecifier') {
          continue;
        }
        if (specifier.exportKind === 'type') {
          this._referencer.currentScope().referenceType(specifier.local);
        } else {
          this._referencer.currentScope().referenceValue(specifier.local);
        }
        // also ignore the exported name
      }
    }
  }

  DeclareModuleExports(node: DeclareModuleExports): void {
    this.visit(node.typeAnnotation);
  }

  DeclareComponent(node: DeclareComponent): void {
    this._referencer
      .currentScope()
      .defineIdentifier(node.id, new ComponentNameDefinition(node.id, node));

    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visitArray(node.params);
    this.visit(node.rest);
    this.visit(node.rendersType);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  DeclareFunction(node: DeclareFunction): void {
    const id = node.id;
    if (id != null) {
      this._referencer
        .currentScope()
        .defineIdentifier(id, new FunctionNameDefinition(id, node));
      this.visit(id.typeAnnotation);
    } else {
      this.visit(node.typeAnnotation);
    }
    this.visit(node.predicate);
  }

  ObjectTypePrivateField(node: ObjectTypePrivateField): void {
    this.visit(node.key);
  }

  TupleTypeElement(node: TupleTypeElement): void {
    this.visit(node.elementType);
  }

  DeclareHook(node: DeclareHook): void {
    this._referencer
      .currentScope()
      .defineIdentifier(node.id, new HookNameDefinition(node.id, node));

    // the function type is stored as an annotation on the ID
    this.visit(node.id.typeAnnotation);
  }

  DeclareInterface(node: DeclareInterface): void {
    this.visitInterfaceDeclaration(node);
  }

  DeclareModule(node: DeclareModule): void {
    this._referencer.scopeManager.nestDeclareModuleScope(node);

    // Do not visit 'id', since module name is neither a reference nor a
    // definition that can be referenced.
    this.visit(node.body);

    this._referencer.close(node);
  }

  DeclareNamespace(node: DeclareNamespace): void {
    // `declare global {}` augments the global scope; it binds no name.
    if (node.global !== true) {
      this._referencer
        .currentScope()
        .defineIdentifier(node.id, new NamespaceNameDefinition(node.id, node));
    }

    this._referencer.scopeManager.nestDeclareNamespaceScope(node);
    this.visit(node.body);
    this._referencer.close(node);
  }

  DeclareOpaqueType(node: DeclareOpaqueType): void {
    this.visitOpaqueType(node);
  }

  DeclareTypeAlias(node: DeclareTypeAlias): void {
    this.visitTypeAlias(node);
  }

  DeclareVariable(node: DeclareVariable): void {
    for (const decl of node.declarations) {
      this.visitPattern(
        decl.id,
        pattern => {
          this._referencer
            .currentScope()
            .defineIdentifier(
              pattern,
              new VariableDefinition(pattern, decl, node),
            );
        },
        typeAnnotation => {
          this.visit(typeAnnotation);
        },
      );
    }
  }

  FunctionTypeAnnotation(node: FunctionTypeAnnotation): void {
    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visit(node.this);
    this.visitArray(node.params);
    this.visit(node.returnType);
    this.visit(node.rest);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  FunctionTypeParam(node: FunctionTypeParam): void {
    // Do not visit 'name' child to prevent name from being treated as a reference.
    // e.g. 'foo' is a parameter name in a type that should not be treated like a
    // definition or reference in `type T = (foo: string) => void`.
    this.visit(node.typeAnnotation);
  }

  HookTypeAnnotation(node: HookTypeAnnotation): void {
    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visitArray(node.params);
    this.visit(node.returnType);
    this.visit(node.rest);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  ComponentTypeAnnotation(node: ComponentTypeAnnotation): void {
    const hasTypeScope = this.maybeCreateTypeScope(node);

    this.visit(node.typeParameters);
    this.visitArray(node.params);
    this.visit(node.rest);
    this.visit(node.rendersType);

    if (hasTypeScope) {
      this._referencer.close(node);
    }
  }

  ComponentTypeParameter(node: ComponentTypeParameter): void {
    // Do not visit 'name' child to prevent name from being treated as a reference.
    // e.g. 'foo' is a parameter name in a type that should not be treated like a
    // definition or reference in `type T = component(foo: string)`.
    this.visit(node.typeAnnotation);
  }

  GenericTypeAnnotation(node: GenericTypeAnnotation): void {
    this.visit(node.id);
    this.visit(node.typeArguments);
  }

  Identifier(node: Identifier): void {
    this._referencer.currentScope().referenceType(node);
  }

  InterfaceDeclaration(node: InterfaceDeclaration): void {
    this.visitInterfaceDeclaration(node);
  }

  ObjectTypeIndexer(node: ObjectTypeIndexer): void {
    // Do not visit 'id' child to prevent id from being treated as a reference.
    // e.g. 'foo' is an unreferenceable name for the indexer parameter in
    // `type T = { [foo: string]: number }`.
    // An unlabeled `[K]: V` with a bare identifier key may reference either a
    // type (index signature) or a value such as a `unique symbol` (computed key).
    const key = node.key;
    if (
      node.id == null &&
      key.type === 'GenericTypeAnnotation' &&
      key.typeArguments == null &&
      key.id.type === 'Identifier'
    ) {
      const keyId = key.id;
      this._referencer.currentScope().referenceDualValueType(keyId);
    } else {
      this.visit(key);
    }
    this.visit(node.value);
    this.visit(node.variance);
  }

  ObjectTypeInternalSlot(node: ObjectTypeInternalSlot): void {
    // Do not visit 'id' child to prevent id from being treated as a reference.
    // e.g. 'foo' is an internal slot name in `type T = { [[foo]]: number }`.
    this.visit(node.value);
  }

  ObjectTypeProperty(node: ObjectTypeProperty): void {
    // Only computed keys (e.g. `[Symbol.iterator]` or `[MY_KEY]`) reference
    // values; non-computed keys like `foo` in `{ foo: string }` are property
    // names, not references.
    if (node.computed === true) {
      this._referencer.visit(node.key);
    }

    this.visit(node.value);
    this.visit(node.variance);
  }

  ObjectTypeMappedTypeProperty(node: ObjectTypeMappedTypeProperty): void {
    this._referencer.scopeManager.nestTypeScope(node);

    // This will create a type defintion for the `key` property.
    this.visit(node.keyTparam);

    // Visit remaining properties.
    this.visit(node.propType);
    this.visit(node.sourceType);
    this.visit(node.nameType);
    this.visit(node.variance);

    this._referencer.close(node);
  }

  OpaqueType(node: OpaqueType): void {
    this.visitOpaqueType(node);
  }

  QualifiedTypeIdentifier(node: QualifiedTypeIdentifier): void {
    // Only the first component of a qualified type identifier is a reference,
    // e.g. 'Foo' in `type T = Foo.Bar.Baz`.
    let currentNode = node.qualification;
    while (currentNode.type === 'QualifiedTypeIdentifier') {
      currentNode = currentNode.qualification;
    }

    // qualified names *usually* only reference values like
    //     import * as Foo from 'foo';
    //     type T = Foo.Bar;
    // however, it is possible for a module to do something like
    //     class Class { ... }
    //     export default { Class }
    // meaning this is also valid
    //     import type Foo from 'foo';
    //     type T = Foo.Class;
    if (currentNode.type === 'Identifier') {
      this._referencer.currentScope().referenceDualValueType(currentNode);
    }
  }

  QualifiedTypeofIdentifier(node: QualifiedTypeofIdentifier): void {
    // Only the first component of a qualified type identifier is a reference,
    // e.g. 'Foo' in `type T = Foo.Bar.Baz`.
    let currentNode = node.qualification;
    while (currentNode.type === 'QualifiedTypeofIdentifier') {
      currentNode = currentNode.qualification;
    }

    if (currentNode.type === 'Identifier') {
      this._referencer.currentScope().referenceDualValueType(currentNode);
    }
  }

  TypeAlias(node: TypeAlias): void {
    this.visitTypeAlias(node);
  }

  TypeofTypeAnnotation(node: TypeofTypeAnnotation): void {
    let currentNode = node.argument;
    while (currentNode.type === 'QualifiedTypeofIdentifier') {
      currentNode = currentNode.qualification;
    }
    if (currentNode.type === 'Identifier') {
      // typeof annotations can only reference values!
      this._referencer.currentScope().referenceValue(currentNode);
    }
    this.visit(node.typeArguments);
  }

  TypeParameter(node: TypeParameter): void {
    const def = new TypeParameterDefinition(node);
    this._referencer.currentScope().defineIdentifier(def.name, def);

    this.visit(node.bound);
    this.visit(node.variance);
    this.visit(node.default);
  }

  TypePredicate(node: TypePredicate): void {
    // Do not visit 'parameterName' child to prevent it from being treated as a
    // type reference in `function f(x: unknown): x is T {}`.
    this.visit(node.typeAnnotation);
  }

  //
  // Oxc-based AST visitors
  //

  maybeCreateOxcTypeScope(
    node: Readonly<{
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
      ...
    }>,
  ): boolean {
    if (
      node.typeParameters != null &&
      node.typeParameters.params != null &&
      node.typeParameters.params.length !== 0
    ) {
      // $FlowExpectedError[incompatible-type] - Oxc type-scope owner
      this._referencer.scopeManager.nestTypeScope(node);
      return true;
    }

    return false;
  }

  visitTypeFunctionParams(params: ReadonlyArray<ESNode>): void {
    for (const param of params) {
      // $FlowExpectedError[prop-missing] - Oxc parameters may carry decorators
      const decorators: ?ReadonlyArray<ESNode> = param.decorators;
      decorators?.forEach(d => this._referencer.visit(d));
      if ((param.type as string) === 'TSParameterProperty') {
        const innerDecorators: ?ReadonlyArray<ESNode> =
          // $FlowExpectedError[prop-missing] - Oxc TSParameterProperty.parameter
          param.parameter?.decorators;
        innerDecorators?.forEach(d => this._referencer.visit(d));
      }
      this.visitPattern(
        param,
        () => {},
        typeAnnotation => {
          this.visit(typeAnnotation);
        },
        {processRightHandNodes: false},
      );
    }
  }

  visitTypeFunctionSignature(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
      ...
    }>,
  ): void {
    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type] - Oxc TSTypeParameterDeclaration
    this.visit(node.typeParameters);
    this.visitTypeFunctionParams(node.params);
    this.visit(node.returnType);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type] - Oxc type-scope owner
      this._referencer.close(node);
    }
  }

  TSTypeAliasDeclaration(
    node: Readonly<{
      id: Identifier,
      typeAnnotation: ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this._referencer.currentScope().defineIdentifier(
      node.id,
      // $FlowExpectedError[incompatible-type] - Oxc TSTypeAliasDeclaration
      new TypeDefinition(node.id, node),
    );

    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeParameters);
    this.visit(node.typeAnnotation);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type]
      this._referencer.close(node);
    }
  }

  FlowOpaqueTypeDeclaration(
    node: Readonly<{
      id: Identifier,
      implType?: ?ESNode,
      legacyUpperBound?: ?ESNode,
      lowerBound?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
      upperBound?: ?ESNode,
    }>,
  ): void {
    this._referencer.currentScope().defineIdentifier(
      node.id,
      // $FlowExpectedError[incompatible-type] - Oxc FlowOpaqueTypeDeclaration
      new TypeDefinition(node.id, node),
    );

    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeParameters);
    this.visit(node.legacyUpperBound);
    this.visit(node.lowerBound);
    this.visit(node.upperBound);
    this.visit(node.implType);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type]
      this._referencer.close(node);
    }
  }

  TSInterfaceDeclaration(
    node: Readonly<{
      body: ESNode,
      extends?: ?ReadonlyArray<ESNode>,
      id: Identifier,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this._referencer.currentScope().defineIdentifier(
      node.id,
      // $FlowExpectedError[incompatible-type] - Oxc TSInterfaceDeclaration
      new TypeDefinition(node.id, node),
    );

    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeParameters);
    this.visitArray(node.extends);
    this.visit(node.body);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type]
      this._referencer.close(node);
    }
  }

  FlowDeclareClass(
    node: Readonly<{
      body: ESNode,
      extends?: ?ESNode,
      id: Identifier,
      implements?: ?ReadonlyArray<ESNode>,
      mixins?: ?ReadonlyArray<ESNode>,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this._referencer.currentScope().defineIdentifier(
      node.id,
      // $FlowExpectedError[incompatible-type] - Oxc FlowDeclareClass
      new ClassNameDefinition(node.id, node),
    );

    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeParameters);
    if (Array.isArray(node.extends)) {
      this.visitArray(node.extends);
    } else {
      this.visit(node.extends);
    }
    this.visitArray(node.implements);
    this.visitArray(node.mixins);
    this.visit(node.body);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type]
      this._referencer.close(node);
    }
  }

  FlowDeclareClassExtendsCall(
    node: Readonly<{
      argument: ESNode,
      callee: ESNode,
      typeArguments?: ?ESNode,
    }>,
  ): void {
    this.visit(node.callee);
    this.visit(node.typeArguments);
    this.visit(node.argument);
  }

  FlowDeclareFunction(
    node: Readonly<{
      id: ?Identifier,
      typeAnnotation: Readonly<{hook?: boolean, ...}>,
    }>,
  ): void {
    const id = node.id;
    if (id != null) {
      if (node.typeAnnotation.hook === true) {
        this._referencer.currentScope().defineIdentifier(
          id,
          // $FlowExpectedError[incompatible-type] - Oxc FlowDeclareFunction (hook)
          new HookNameDefinition(id, node),
        );
      } else {
        this._referencer.currentScope().defineIdentifier(
          id,
          // $FlowExpectedError[incompatible-type] - Oxc FlowDeclareFunction
          new FunctionNameDefinition(id, node),
        );
      }
    }
    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeAnnotation);
  }

  FlowDeclareModuleExports(node: Readonly<{typeAnnotation: ESNode}>): void {
    this.visit(node.typeAnnotation);
  }

  FlowComponentDeclaration(
    node: Readonly<{
      id: Identifier,
      params: Readonly<{
        items: ReadonlyArray<Readonly<{typeAnnotation?: ?ESNode}>>,
        rest?: ?Readonly<{typeAnnotation?: ?ESNode}>,
      }>,
      renders?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this._referencer.currentScope().defineIdentifier(
      node.id,
      // $FlowExpectedError[incompatible-type] - Oxc ambient FlowComponentDeclaration
      new ComponentNameDefinition(node.id, node),
    );

    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeParameters);
    for (const param of node.params.items) {
      this.visit(param.typeAnnotation);
    }
    if (node.params.rest != null) {
      this.visit(node.params.rest.typeAnnotation);
    }
    this.visit(node.renders);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type]
      this._referencer.close(node);
    }
  }

  FlowHookDeclaration(
    node: Readonly<{
      id: ?Identifier,
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    const id = node.id;
    if (id != null) {
      this._referencer.currentScope().defineIdentifier(
        id,
        // $FlowExpectedError[incompatible-type] - Oxc ambient FlowHookDeclaration
        new HookNameDefinition(id, node),
      );
    }
    this.visitTypeFunctionSignature(node);
  }

  TSDeclareFunction(
    node: Readonly<{
      id: ?Identifier,
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    const id = node.id;
    if (id != null) {
      this._referencer.currentScope().defineIdentifier(
        id,
        // $FlowExpectedError[incompatible-type] - Oxc TSDeclareFunction
        new FunctionNameDefinition(id, node),
      );
    }
    this.visitTypeFunctionSignature(node);
  }

  TSEmptyBodyFunctionExpression(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this.visitTypeFunctionSignature(node);
  }

  TSFunctionType(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this.visitTypeFunctionSignature(node);
  }

  TSConstructorType(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this.visitTypeFunctionSignature(node);
  }

  TSCallSignatureDeclaration(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this.visitTypeFunctionSignature(node);
  }

  TSConstructSignatureDeclaration(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    this.visitTypeFunctionSignature(node);
  }

  TSMethodSignature(
    node: Readonly<{
      computed: boolean,
      key: ESNode,
      params: ReadonlyArray<ESNode>,
      returnType?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    if (node.computed === true) {
      this._referencer.visit(node.key);
    }
    this.visitTypeFunctionSignature(node);
  }

  TSPropertySignature(
    node: Readonly<{
      computed: boolean,
      key: ESNode,
      typeAnnotation?: ?ESNode,
    }>,
  ): void {
    if (node.computed === true) {
      const key = node.key;
      if (key.type === 'Identifier') {
        // Unlabeled Flow indexers `{ [K]: V }` and TS computed symbol keys
        // `{ [SYM]: V }` share this AST shape; resolve against both namespaces.
        this._referencer.currentScope().referenceDualValueType(key);
      } else {
        this._referencer.visit(key);
      }
    }
    this.visit(node.typeAnnotation);
  }

  TSIndexSignature(
    node: Readonly<{
      parameters: ReadonlyArray<Readonly<{typeAnnotation?: ?ESNode}>>,
      typeAnnotation?: ?ESNode,
    }>,
  ): void {
    for (const param of node.parameters) {
      this.visit(param.typeAnnotation);
    }
    this.visit(node.typeAnnotation);
  }

  FlowFunctionType(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      rest?: ?ESNode,
      returnType?: ?ESNode,
      thisParam?: ?Readonly<{typeAnnotation?: ?ESNode}>,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeParameters);
    if (node.thisParam != null) {
      this.visit(node.thisParam.typeAnnotation);
    }
    this.visitArray(node.params);
    this.visit(node.returnType);
    this.visit(node.rest);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type]
      this._referencer.close(node);
    }
  }

  FlowFunctionTypeParameter(node: Readonly<{typeAnnotation: ESNode}>): void {
    this.visit(node.typeAnnotation);
  }

  FlowComponentType(
    node: Readonly<{
      params: ReadonlyArray<ESNode>,
      renders?: ?ESNode,
      rest?: ?ESNode,
      typeParameters?: ?Readonly<{params?: ?ReadonlyArray<ESNode>}>,
    }>,
  ): void {
    const hasTypeScope = this.maybeCreateOxcTypeScope(node);

    // $FlowExpectedError[incompatible-type]
    this.visit(node.typeParameters);
    this.visitArray(node.params);
    this.visit(node.rest);
    this.visit(node.renders);

    if (hasTypeScope) {
      // $FlowExpectedError[incompatible-type]
      this._referencer.close(node);
    }
  }

  FlowComponentTypeParameter(node: Readonly<{typeAnnotation: ESNode}>): void {
    this.visit(node.typeAnnotation);
  }

  FlowComponentTypeRestParameter(
    node: Readonly<{typeAnnotation: ESNode}>,
  ): void {
    this.visit(node.typeAnnotation);
  }

  FlowObjectTypeProperty(
    node: Readonly<{
      computed: boolean,
      key: ESNode,
      value?: ?ESNode,
    }>,
  ): void {
    if (node.computed === true) {
      this._referencer.visit(node.key);
    }
    this.visit(node.value);
  }

  FlowObjectTypeIndexer(
    node: Readonly<{
      id: ?ESNode,
      key: ESNode,
      value: ESNode,
    }>,
  ): void {
    const key = node.key;
    if ((key.type as string) === 'TSTypeReference') {
      const ref: interface {
        readonly typeArguments: ?ESNode,
        readonly typeName: ESNode,
      } =
        // $FlowExpectedError[incompatible-type] - Oxc TSTypeReference
        key;
      const typeName = ref.typeName;
      if (
        node.id == null &&
        ref.typeArguments == null &&
        typeName.type === 'Identifier'
      ) {
        this._referencer.currentScope().referenceDualValueType(typeName);
      } else {
        this.visit(key);
      }
    } else {
      this.visit(key);
    }
    this.visit(node.value);
  }

  FlowObjectTypeInternalSlot(node: Readonly<{value: ESNode}>): void {
    this.visit(node.value);
  }

  TSNamedTupleMember(node: Readonly<{elementType: ESNode}>): void {
    this.visit(node.elementType);
  }

  TSQualifiedName(node: Readonly<{left: ESNode}>): void {
    let currentNode = node.left;
    while ((currentNode.type as string) === 'TSQualifiedName') {
      // $FlowExpectedError[incompatible-type] - Oxc TSQualifiedName
      const qual: interface {readonly left: ESNode} = currentNode;
      currentNode = qual.left;
    }
    if (currentNode.type === 'Identifier') {
      this._referencer.currentScope().referenceDualValueType(currentNode);
    }
  }

  TSTypeQuery(
    node: Readonly<{
      exprName: ESNode,
      typeArguments?: ?ESNode,
    }>,
  ): void {
    let currentNode = node.exprName;
    while ((currentNode.type as string) === 'TSQualifiedName') {
      // $FlowExpectedError[incompatible-type] - Oxc TSQualifiedName
      const qual: interface {readonly left: ESNode} = currentNode;
      currentNode = qual.left;
    }
    if (currentNode.type === 'Identifier') {
      this._referencer.currentScope().referenceValue(currentNode);
    } else {
      this.visit(currentNode);
    }
    this.visit(node.typeArguments);
  }

  TSImportType(
    node: Readonly<{
      typeArguments?: ?ESNode,
    }>,
  ): void {
    this.visit(node.typeArguments);
  }

  TSTypeParameter(
    node: Readonly<{
      constraint?: ?ESNode,
      default?: ?ESNode,
      name: Identifier,
    }>,
  ): void {
    // $FlowExpectedError[incompatible-type] - Oxc TSTypeParameter
    const def = new TypeParameterDefinition(node);
    this._referencer.currentScope().defineIdentifier(def.name, def);

    this.visit(node.constraint);
    this.visit(node.default);
  }

  TSConditionalType(
    node: Readonly<{
      checkType: ESNode,
      extendsType: ESNode,
      falseType: ESNode,
      trueType: ESNode,
    }>,
  ): void {
    this.visit(node.checkType);
    // $FlowExpectedError[incompatible-type] - Oxc TSConditionalType
    this._referencer.scopeManager.nestTypeScope(node);
    this.visit(node.extendsType);
    this.visit(node.trueType);
    // $FlowExpectedError[incompatible-type] - Oxc TSConditionalType
    this._referencer.close(node);
    this.visit(node.falseType);
  }

  TSMappedType(
    node: Readonly<{
      constraint?: ?ESNode,
      key: Identifier,
      nameType?: ?ESNode,
      typeAnnotation?: ?ESNode,
    }>,
  ): void {
    this.visit(node.constraint);

    // $FlowExpectedError[incompatible-type] - Oxc TSMappedType
    this._referencer.scopeManager.nestTypeScope(node);

    // $FlowExpectedError[incompatible-type] - Oxc TSMappedType
    const def = new TypeParameterDefinition(node, node.key);
    this._referencer.currentScope().defineIdentifier(def.name, def);

    this.visit(node.nameType);
    this.visit(node.typeAnnotation);

    // $FlowExpectedError[incompatible-type] - Oxc TSMappedType
    this._referencer.close(node);
  }

  TSTypePredicate(node: Readonly<{typeAnnotation?: ?ESNode}>): void {
    this.visit(node.typeAnnotation);
  }

  MemberExpression(
    node: Readonly<{
      computed: boolean,
      object: ESNode,
      property: ESNode,
    }>,
  ): void {
    let currentNode = node.object;
    while (currentNode.type === 'MemberExpression') {
      if (currentNode.computed === true) {
        this._referencer.visit(currentNode.property);
      }
      currentNode = currentNode.object;
    }
    if (currentNode.type === 'Identifier') {
      this._referencer.currentScope().referenceDualValueType(currentNode);
    } else {
      this._referencer.visit(currentNode);
    }
    if (node.computed === true) {
      this._referencer.visit(node.property);
    }
  }
}

export {TypeVisitor};
