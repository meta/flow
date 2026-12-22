/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

export type * from './generated/ast';
export type { ParserOptions } from './src/options';
export { ParserOptionsKeys } from './src/options';
export { parse } from './src/compat';
export type { TraverserCallback, TraverserOptions } from './src/traverse';
export {
  FlowVisitorKeys,
  isNode,
  getVisitorKeys,
  SimpleTraverser,
  SimpleTraverserSkip,
  SimpleTraverserBreak,
} from './src/traverse';
export type { TransformCallback, TransformOptions } from './src/transform';
export {
  astArrayMutationHelpers,
  astNodeMutationHelpers,
  SimpleTransform,
  mutateESTreeASTForPrettier,
} from './src/transform';
export { Transforms } from './src/transforms';
