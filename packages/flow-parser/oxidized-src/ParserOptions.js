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

import type {Expression} from 'flow-estree';

export type ParserOptions = {
  allowReturnOutsideFunction?: boolean,
  babel?: boolean,
  flow?: 'all' | 'detect' | 'require-pragma',
  enableExperimentalComponentSyntax?: boolean,
  enableExperimentalDecorators?: boolean,
  enableExperimentalFlowMatchSyntax?: boolean,
  enableExperimentalFlowRecordSyntax?: boolean,
  enableEnums?: boolean,
  enableRecords?: boolean,
  enableTypes?: boolean,
  oxcTypeFeatureParserRules?: 'off' | 'wave1' | 'wave2',
  reactRuntimeTarget?: '18' | '19',
  sourceFilename?: string,
  sourceType?: 'module' | 'script' | 'unambiguous',
  throwOnParseErrors?: boolean,
  tokens?: boolean,
  transformOptions?: {
    readonly TransformEnumSyntax?: {
      readonly enable: boolean,
      readonly getRuntime?: () => Expression,
    },
  },
};

export const ParserOptionsKeys /*: ReadonlySet<keyof ParserOptions> */ = new Set([
  'allowReturnOutsideFunction',
  'babel',
  'flow',
  'enableExperimentalComponentSyntax',
  'enableExperimentalFlowMatchSyntax',
  'enableExperimentalFlowRecordSyntax',
  'oxcTypeFeatureParserRules',
  'reactRuntimeTarget',
  'sourceFilename',
  'sourceType',
  'throwOnParseErrors',
  'tokens',
  'transformOptions',
]);
