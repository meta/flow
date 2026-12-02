/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 *
 * @flow strict-local
 * @format
 */

'use strict';

import type {ESNode, Expression, Identifier} from 'flow-estree';

import {isMemberExpressionWithNonComputedProperty} from 'flow-estree';

// Keep in sync with flow_lexer.rs's LexMode::Type keyword table.
const FLOW_TYPE_KEYWORDS: ReadonlySet<string> = new Set([
  'any',
  'asserts',
  'bigint',
  'bool',
  'boolean',
  'const',
  'empty',
  'extends',
  'false',
  'implies',
  'import',
  'infer',
  'interface',
  'is',
  'keyof',
  'mixed',
  'never',
  'new',
  'null',
  'number',
  'readonly',
  'static',
  'string',
  'symbol',
  'true',
  'typeof',
  'undefined',
  'unknown',
  'void',
  'writeonly',
]);

// Contextual identifiers that start special type forms in `type_inner`.
const FLOW_CONTEXTUAL_TYPE_STARTERS: ReadonlySet<string> = new Set([
  'component',
  'renders',
]);

function unwrapQualifiedMemberExpression(
  node: ESNode,
): ?Readonly<{root: Identifier, depth: number}> {
  if (node.type === 'Identifier') {
    return {root: node, depth: 0};
  }
  if (
    isMemberExpressionWithNonComputedProperty(node) &&
    node.property.type === 'Identifier'
  ) {
    const inner = unwrapQualifiedMemberExpression(node.object);
    if (inner == null) {
      return null;
    }
    return {root: inner.root, depth: inner.depth + 1};
  }
  return null;
}

/**
 * Returns whether `key` is a valid Flow computed key that round-trips cleanly
 * through `flow-parser` and Flow's typechecker / type-sig pipeline.
 *
 * `isAccessor` distinguishes `get [key]()` / `set [key]()` (parsed with normal
 * JS object key rules in `type_parser.rs`) from `[key]()` / `[key]: T` (parsed
 * via `bracket_property` in `LexMode::Type`).
 */
export function isFlowParsableComputedKey(
  key: Expression,
  isAccessor: boolean,
): boolean {
  if (
    key.type === 'Literal' &&
    (key.literalType === 'string' || key.literalType === 'numeric')
  ) {
    return true;
  }
  if (
    key.type === 'UnaryExpression' &&
    key.operator === '-' &&
    key.prefix &&
    key.argument.type === 'Literal' &&
    key.argument.literalType === 'numeric'
  ) {
    return true;
  }

  const qualified = unwrapQualifiedMemberExpression(key);
  if (qualified == null) {
    return false;
  }

  if (isAccessor) {
    return true;
  }

  if (qualified.depth > 0 && qualified.root.name === 'Symbol') {
    // `bracket_property` routes `[Symbol.` to `well_known_symbol_property`,
    // which parses exactly `Symbol.<TIdentifier>]` in `LexMode::Type`.
    return (
      qualified.depth === 1 &&
      key.type === 'MemberExpression' &&
      key.property.type === 'Identifier' &&
      !FLOW_TYPE_KEYWORDS.has(key.property.name)
    );
  }

  return (
    !FLOW_TYPE_KEYWORDS.has(qualified.root.name) &&
    !FLOW_CONTEXTUAL_TYPE_STARTERS.has(qualified.root.name)
  );
}
