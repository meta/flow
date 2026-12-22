/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type { Expression } from '../generated/ast';

export interface ParserOptions {
  allowReturnOutsideFunction?: boolean;
  babel?: boolean;
  flow?: 'all' | 'detect' | 'require-pragma';
  enableExperimentalComponentSyntax?: boolean;
  enableExperimentalDecorators?: boolean;
  enableExperimentalFlowMatchSyntax?: boolean;
  enableExperimentalFlowRecordSyntax?: boolean;
  enableEnums?: boolean;
  enableRecords?: boolean;
  enableTypes?: boolean;
  oxcTypeFeatureParserRules?: 'off' | 'wave1' | 'wave2';
  reactRuntimeTarget?: '18' | '19';
  sourceFilename?: string;
  sourceType?: 'module' | 'script' | 'unambiguous';
  throwOnParseErrors?: boolean;
  tokens?: boolean;
  transformOptions?: {
    readonly TransformEnumSyntax?: {
      readonly enable: boolean;
      readonly getRuntime?: () => Expression;
    };
  };
}

export interface NormalizedParserOptions extends Omit<ParserOptions, 'sourceType' | 'flow'> {
  flow: 'all' | 'detect' | 'require-pragma';
  sourceType?: 'module' | 'script';
  tokens: boolean;
  allowReturnOutsideFunction: boolean;
}

export const ParserOptionsKeys: ReadonlySet<string> = new Set([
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

const DEFAULTS: { readonly flow: 'require-pragma' } = {
  flow: 'require-pragma',
};

export function getOptions(opts?: Readonly<ParserOptions>): NormalizedParserOptions {
  const raw: ParserOptions = { ...DEFAULTS, ...(opts ?? {}) };
  if (raw.flow === undefined) {
    raw.flow = DEFAULTS.flow;
  }

  if (
    raw.flow !== 'all' &&
    raw.flow !== 'detect' &&
    raw.flow !== 'require-pragma'
  ) {
    throw new Error('flow option must be "all", "detect", or "require-pragma"');
  }

  let sourceType: 'module' | 'script' | undefined;
  if (raw.sourceType === 'unambiguous' || raw.sourceType == null) {
    sourceType = undefined;
  } else if (raw.sourceType === 'script' || raw.sourceType === 'module') {
    sourceType = raw.sourceType;
  } else {
    throw new Error(
      'sourceType option must be "script", "module", or "unambiguous" if set',
    );
  }

  if (
    sourceType === undefined &&
    typeof raw.sourceFilename === 'string' &&
    /\.(mjs|mts)(\.flow)?$/.test(raw.sourceFilename)
  ) {
    sourceType = 'module';
  }

  const enableExperimentalComponentSyntax =
    raw.enableExperimentalComponentSyntax ?? true;
  const enableExperimentalFlowMatchSyntax =
    raw.enableExperimentalFlowMatchSyntax ?? true;
  const enableExperimentalFlowRecordSyntax =
    raw.enableExperimentalFlowRecordSyntax ?? true;
  const enableRecords = enableExperimentalFlowRecordSyntax;
  const enableEnums = raw.enableEnums ?? true;
  const enableExperimentalDecorators = raw.enableExperimentalDecorators ?? true;

  if (
    raw.oxcTypeFeatureParserRules != null &&
    raw.oxcTypeFeatureParserRules !== 'off' &&
    raw.oxcTypeFeatureParserRules !== 'wave1' &&
    raw.oxcTypeFeatureParserRules !== 'wave2'
  ) {
    throw new Error(
      'oxcTypeFeatureParserRules option must be "off", "wave1", or "wave2" if set',
    );
  }

  return {
    ...raw,
    flow: raw.flow,
    sourceType,
    enableExperimentalComponentSyntax,
    enableExperimentalFlowMatchSyntax,
    enableExperimentalFlowRecordSyntax,
    enableRecords,
    enableEnums,
    enableExperimentalDecorators,
    tokens: raw.tokens === true,
    allowReturnOutsideFunction: raw.allowReturnOutsideFunction === true,
  };
}
