/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict
 * @noformat
 */

'use strict';

import type {VisitorOptions} from './VisitorBase';
import type {
  ArrayExpression,
  ArrayPattern,
  AssignmentExpression,
  AssignmentPattern,
  BindingName,
  CallExpression,
  ESNode,
  Identifier,
  MemberExpression,
  ObjectPattern,
  ParameterProperty,
  Property,
  RestElement,
  SpreadElement,
  TypeAnnotation,
} from 'flow-estree';

import {VisitorBase} from './VisitorBase';

type PatternVisitorIdentifierCallback = (
  pattern: Identifier,
  info: {
    assignments: Array<AssignmentPattern | AssignmentExpression>,
    rest: boolean,
    topLevel: boolean,
  },
) => void;
type PatternVisitorTypeAnnotationCallback = (
  typeAnnotation: TypeAnnotation,
  pattern: BindingName,
) => void;


function isPattern(node: ESNode): boolean {
  const nodeType: string = node.type;
  return (
    nodeType === 'Identifier' ||
    nodeType === 'ObjectPattern' ||
    nodeType === 'ArrayPattern' ||
    nodeType === 'SpreadElement' ||
    nodeType === 'RestElement' ||
    nodeType === 'AssignmentPattern' ||
    nodeType === 'ParameterProperty' ||
    nodeType === 'TSParameterProperty'
  );
}

type PatternVisitorOptions = VisitorOptions;

class PatternVisitor extends VisitorBase {
  static isPattern: typeof isPattern = isPattern;

  readonly _rootPattern: ESNode;
  readonly _identifierCallback: PatternVisitorIdentifierCallback;
  readonly _typeAnnotationCallback: PatternVisitorTypeAnnotationCallback;
  readonly _assignments: Array<AssignmentPattern | AssignmentExpression> = [];
  readonly rightHandNodes: Array<ESNode> = [];
  readonly _restElements: Array<RestElement> = [];

  constructor(
    options: PatternVisitorOptions,
    rootPattern: ESNode,
    identifierCallback: PatternVisitorIdentifierCallback,
    typeAnnotationCallback: PatternVisitorTypeAnnotationCallback,
  ) {
    super(options);
    this._rootPattern = rootPattern;
    this._identifierCallback = identifierCallback;
    this._typeAnnotationCallback = typeAnnotationCallback;
  }

  //
  // Visitors
  //

  _pushDecorators(
    node: interface {readonly decorators?: ?ReadonlyArray<ESNode>},
  ): void {
    if (node.decorators != null && node.decorators.length > 0) {
      this.rightHandNodes.push(...node.decorators);
    }
  }

  ArrayExpression(node: ArrayExpression): void {
    this.visitArray(node.elements);
  }

  ArrayPattern(pattern: ArrayPattern): void {
    this._pushDecorators(pattern);
    for (const element of pattern.elements) {
      this.visit(element);
    }
    if (pattern.typeAnnotation) {
      this._typeAnnotationCallback(pattern.typeAnnotation, pattern);
    }
  }

  AssignmentExpression(node: AssignmentExpression): void {
    this._assignments.push(node);
    this.visit(node.left);
    this.rightHandNodes.push(node.right);
    this._assignments.pop();
  }

  AssignmentPattern(pattern: AssignmentPattern): void {
    this._pushDecorators(pattern);
    this._assignments.push(pattern);
    this.visit(pattern.left);
    this.rightHandNodes.push(pattern.right);
    this._assignments.pop();
    // $FlowExpectedError[prop-missing] - Oxc AssignmentPattern may carry typeAnnotation
    const typeAnnotation: ?TypeAnnotation = pattern.typeAnnotation;
    if (typeAnnotation != null) {
      // $FlowExpectedError[incompatible-type]
      this._typeAnnotationCallback(typeAnnotation, pattern);
    }
  }

  CallExpression(node: CallExpression): void {
    // arguments are right hand nodes.
    node.arguments.forEach(a => {
      this.rightHandNodes.push(a);
    });
    this.visit(node.callee);
  }

  Identifier(pattern: Identifier): void {
    this._pushDecorators(pattern);
    const lastRestElement =
      this._restElements[this._restElements.length - 1] ?? null;

    this._identifierCallback(pattern, {
      topLevel: pattern === this._rootPattern,
      rest: lastRestElement != null && lastRestElement.argument === pattern,
      assignments: this._assignments,
    });
    if (pattern.typeAnnotation) {
      this._typeAnnotationCallback(pattern.typeAnnotation, pattern);
    }
  }

  MemberExpression(node: MemberExpression): void {
    // Computed property's key is a right hand node.
    if (node.computed === true) {
      this.rightHandNodes.push(node.property);
    }

    // the object is only read, write to its property.
    this.rightHandNodes.push(node.object);
  }

  ObjectPattern(pattern: ObjectPattern): void {
    this._pushDecorators(pattern);
    for (const property of pattern.properties) {
      this.visit(property);
    }
    if (pattern.typeAnnotation) {
      this._typeAnnotationCallback(pattern.typeAnnotation, pattern);
    }
  }

  ParameterProperty(pattern: ParameterProperty): void {
    const key = pattern.key;
    if (key.type === 'Identifier') {
      this.visit(key);
      if (pattern.typeAnnotation != null) {
        this._typeAnnotationCallback(pattern.typeAnnotation, key);
      }
    } else if (pattern.computed) {
      this.rightHandNodes.push(key);
    }

    if (pattern.value != null) {
      this.rightHandNodes.push(pattern.value);
    }
    this.rightHandNodes.push(...pattern.decorators);
  }

  TSParameterProperty(
    pattern: Readonly<{
      decorators?: ?ReadonlyArray<ESNode>,
      parameter: ESNode,
    }>,
  ): void {
    this._pushDecorators(pattern);
    this.visit(pattern.parameter);
  }

  Property(property: Property): void {
    // Computed property's key is a right hand node.
    if (property.computed) {
      this.rightHandNodes.push(property.key);
    }

    // If it's shorthand, its key is same as its value.
    // If it's shorthand and has its default value, its key is same as its value.left (the value is AssignmentPattern).
    // If it's not shorthand, the name of new variable is its value's.
    this.visit(property.value);
  }

  RestElement(pattern: RestElement): void {
    this._pushDecorators(pattern);
    this._restElements.push(pattern);
    this.visit(pattern.argument);
    this._restElements.pop();
    // $FlowExpectedError[prop-missing] - Oxc RestElement carries typeAnnotation directly
    const typeAnnotation: ?TypeAnnotation = pattern.typeAnnotation;
    if (typeAnnotation != null) {
      // $FlowExpectedError[incompatible-type]
      this._typeAnnotationCallback(typeAnnotation, pattern);
    }
  }

  SpreadElement(node: SpreadElement): void {
    this.visit(node.argument);
  }

  TSNonNullExpression(node: Readonly<{expression: ESNode}>): void {
    this.visit(node.expression);
  }

  TSAsExpression(
    node: Readonly<{expression: ESNode, typeAnnotation: ESNode}>,
  ): void {
    this.visit(node.expression);
    if (!isConstAssertionType(node.typeAnnotation)) {
      // $FlowExpectedError[incompatible-type] - Oxc TSAsExpression typeAnnotation
      this._typeAnnotationCallback(node.typeAnnotation, node);
    }
  }

  TSSatisfiesExpression(
    node: Readonly<{expression: ESNode, typeAnnotation: ESNode}>,
  ): void {
    this.visit(node.expression);
    // $FlowExpectedError[incompatible-type] - Oxc TSSatisfiesExpression typeAnnotation
    this._typeAnnotationCallback(node.typeAnnotation, node);
  }

  TSTypeAssertion(
    node: Readonly<{expression: ESNode, typeAnnotation: ESNode}>,
  ): void {
    this.visit(node.expression);
    if (!isConstAssertionType(node.typeAnnotation)) {
      // $FlowExpectedError[incompatible-type] - Oxc TSTypeAssertion typeAnnotation
      this._typeAnnotationCallback(node.typeAnnotation, node);
    }
  }

  TypeAnnotation(_node: TypeAnnotation): void {
    // we don't want to visit types implicitly
  }

  TSTypeAnnotation(_node: ESNode): void {
    // we don't want to visit types implicitly
  }
}

function isConstAssertionType(node: ESNode): boolean {
  const nodeType: string = node.type;
  if (nodeType !== 'TSTypeReference') {
    return false;
  }
  // $FlowExpectedError[prop-missing] - Oxc TSTypeReference fields
  const {typeArguments, typeName} = node;
  return (
    typeArguments == null &&
    typeName != null &&
    typeName.type === 'Identifier' &&
    typeName.name === 'const'
  );
}

export type {
  PatternVisitorIdentifierCallback,
  PatternVisitorTypeAnnotationCallback,
  PatternVisitorOptions,
};
export {PatternVisitor};
