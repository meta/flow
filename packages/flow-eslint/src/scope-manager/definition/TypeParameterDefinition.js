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

import type {TypeParameter, Identifier} from 'flow-estree';

import {DefinitionType} from './DefinitionType';
import {DefinitionBase} from './DefinitionBase';

class TypeParameterDefinition extends DefinitionBase<
  typeof DefinitionType.TypeParameter,
  TypeParameter,
  null,
  Identifier,
> {
  declare readonly type: typeof DefinitionType.TypeParameter;

  constructor(node: TypeParameterDefinition['node'], name?: Identifier) {
    // The ScopeManager API expects an Identifier node that can be referenced
    // for each definition. Legacy Flow TypeParameter nodes store `name` as a
    // string, while Oxc TSTypeParameter nodes store an Identifier directly
    // (and TSMappedType passes `node.key` as `name`).
    const id: Identifier =
      name != null
        ? name
        : typeof node.name === 'string'
          ? {
              type: 'Identifier',
              loc: node.loc,
              name: node.name,
              parent: node,
              range: node.range,
              optional: false,
              typeAnnotation: null,
            }
          : // $FlowExpectedError[incompatible-type] - Oxc TSTypeParameter.name is an Identifier
            node.name;
    super(DefinitionType.TypeParameter, id, node, null);
  }

  readonly isTypeDefinition: boolean = true;
  readonly isVariableDefinition: boolean = false;
}

export {TypeParameterDefinition};
