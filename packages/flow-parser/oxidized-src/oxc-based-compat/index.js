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

import type {Program as ESTreeProgram} from 'flow-estree';
import type {ParserOptions} from '../ParserOptions';
import type {BabelFile} from '../babel/BabelAST';
import type {OxcBasedModule} from './OxcAST';

// $FlowExpectedError[untyped-import] - `flow-parser/oxc-based` ships `.d.ts` typings
import * as OxcBasedRaw from '../../oxc-based';
import FlowVisitorKeys from '../generated/ESTreeVisitorKeys';
import * as TransformComponentSyntax from '../estree/TransformComponentSyntax';
import * as TransformEnumSyntax from '../estree/TransformEnumSyntax';
import * as TransformMatchSyntax from '../estree/TransformMatchSyntax';
import * as TransformRecordSyntax from '../estree/TransformRecordSyntax';
import * as StripFlowTypesForBabel from '../estree/StripFlowTypesForBabel';
import * as StripFlowTypes from '../estree/StripFlowTypes';
import {convertOxcProgramToFlowESTree} from './convertOxcToFlowESTree';

const OxcBased: OxcBasedModule = OxcBasedRaw;

declare function parse(
  code: string,
  opts: Readonly<{...ParserOptions, babel: true}>,
): BabelFile;
// eslint-disable-next-line no-redeclare
declare function parse(
  code: string,
  opts?:
    | Readonly<{...ParserOptions, babel?: false | void}>
    | Readonly<{...ParserOptions, babel: false}>,
): ESTreeProgram;

// eslint-disable-next-line no-redeclare
export function parse(
  code: string,
  opts?: ParserOptions,
): BabelFile | ESTreeProgram {
  if (opts?.babel === true) {
    return OxcBased.parse(code, {...opts, babel: true});
  }
  const oxcProgram =
    opts == null
      ? OxcBased.parse(code)
      : OxcBased.parse(code, {...opts, babel: false});
  return convertOxcProgramToFlowESTree(oxcProgram, code, opts);
}

export type {BabelComment} from '../babel/BabelAST';
export type {ParserOptions} from '../ParserOptions';
export * from '../ParserOptions';
export * from '../traverse/SimpleTraverser';
export * from '../transform/SimpleTransform';
export * from '../traverse/getVisitorKeys';
export {FlowVisitorKeys};
export * as astArrayMutationHelpers from '../transform/astArrayMutationHelpers';
export * as astNodeMutationHelpers from '../transform/astNodeMutationHelpers';
export {default as mutateESTreeASTForPrettier} from '../utils/mutateESTreeASTForPrettier';

const Transforms = {
  transformEnumSyntax: TransformEnumSyntax.transformProgram,
  transformMatchSyntax: TransformMatchSyntax.transformProgram,
  transformComponentSyntax: TransformComponentSyntax.transformProgram,
  transformRecordSyntax: TransformRecordSyntax.transformProgram,
  stripFlowTypesForBabel: StripFlowTypesForBabel.transformProgram,
  stripFlowTypes: StripFlowTypes.transformProgram,
};
export {Transforms};
