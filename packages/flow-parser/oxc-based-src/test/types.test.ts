/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import {
  parse,
  ParserOptionsKeys,
  SimpleTraverser,
  SimpleTraverserSkip,
  SimpleTraverserBreak,
  SimpleTransform,
  getVisitorKeys,
  isNode,
  FlowVisitorKeys,
  astArrayMutationHelpers,
  astNodeMutationHelpers,
  mutateESTreeASTForPrettier,
  Transforms,
  type Program,
  type BabelFile,
  type ParserOptions,
  type ESNode,
  type FormalParameter,
  type FunctionDeclaration,
  type ClassDeclaration,
  type TSAbstractMethodDefinition,
  type TSAbstractPropertyDefinition,
  type TSAbstractAccessorProperty,
  type ExportNamespaceSpecifier,
  type OptionalCallExpression,
  type OptionalMemberExpression,
  type ExportDefaultDeclaration,
  type TSEnumDeclaration,
  type FlowComponentDeclaration,
  type FlowMatchExpression,
  type FlowNullableType,
  type FlowOpaqueTypeDeclaration,
  type Identifier,
  type Literal,
  type Property,
  type RestElement,
} from '../../oxc-based';

const prog: Program = parse('const x = 1;');
const prog2: Program = parse('const x = 1;', { flow: 'all', tokens: true });
const file: BabelFile = parse('export * as ns from "m";', { babel: true });
const maybe: Program | BabelFile = parse('const x = 1;', {} as ParserOptions);

const estreeCommentsLen: number = prog.comments.length;
// @ts-expect-error BabelFile.program omits ESTree `comments`
void file.program.comments;

const srcType: 'script' | 'module' = prog.sourceType;
const hasTokens: number = prog2.tokens?.length ?? 0;
const arbitraryKey: string = 'flow';
const hasKey: boolean = ParserOptionsKeys.has(arbitraryKey);

SimpleTraverser.traverse(file, { enter() {}, leave() {} });

function checkParam(p: FormalParameter): void {
  if (p.optional === true) {
    void p.optional;
  }
  if (p.decorators && p.decorators.length > 0) {
    const expr = p.decorators[0].expression;
    void expr;
  }
}

SimpleTraverser.traverse(prog, {
  enter(node: ESNode) {
    if (node.type === 'FlowComponentDeclaration') {
      const comp: FlowComponentDeclaration = node;
      void comp.params.items;
    } else if (node.type === 'FlowMatchExpression') {
      const m: FlowMatchExpression = node;
      void m.cases;
    } else if (node.type === 'FlowNullableType') {
      const n: FlowNullableType = node;
      void n.typeAnnotation;
    } else if (node.type === 'FlowOpaqueTypeDeclaration') {
      const o: FlowOpaqueTypeDeclaration = node;
      void o.id.name;
    } else if (node.type === 'Identifier') {
      const id: Identifier = node;
      void id.loc.start.line;
    } else if (node.type === 'Literal') {
      const lit: Literal = node;
      void lit.raw;
    } else if (node.type === 'Property') {
      const prop: Property = node;
      void prop.key;
    } else if (node.type === 'RestElement') {
      const rest: RestElement = node;
      void rest.argument;
    } else if (node.type === 'FunctionDeclaration') {
      const fn: FunctionDeclaration = node;
      void fn.params;
    } else if (node.type === 'ClassDeclaration') {
      const cls: ClassDeclaration = node;
      void cls.body;
    } else if (node.type === 'TSAbstractMethodDefinition') {
      const m: TSAbstractMethodDefinition = node;
      void m.key;
    } else if (node.type === 'TSAbstractPropertyDefinition') {
      const p: TSAbstractPropertyDefinition = node;
      void p.key;
    } else if (node.type === 'TSAbstractAccessorProperty') {
      const a: TSAbstractAccessorProperty = node;
      void a.key;
    } else if (node.type === 'ExportNamespaceSpecifier') {
      const ns: ExportNamespaceSpecifier = node;
      void ns.exported;
    } else if (node.type === 'OptionalCallExpression') {
      const oc: OptionalCallExpression = node;
      void oc.callee;
    } else if (node.type === 'OptionalMemberExpression') {
      const om: OptionalMemberExpression = node;
      void om.object;
    } else if (node.type === 'ExportDefaultDeclaration') {
      const ed: ExportDefaultDeclaration = node;
      if (ed.exportKind === 'type') {
        void ed.declaration;
      }
    } else if (node.type === 'TSEnumDeclaration') {
      const en: TSEnumDeclaration = node;
      if (en.body.explicitType === 'symbol') {
        void en.body.members;
      }
    }
    if (node.type === 'EmptyStatement') {
      throw SimpleTraverserSkip;
    }
    if (node.type === 'DebuggerStatement') {
      throw SimpleTraverserBreak;
    }
  },
  leave() {},
  visitorKeys: FlowVisitorKeys,
});

const transformed: Program = SimpleTransform.transformProgram(prog, {
  transform(node) {
    if (isNode(node) && node.type === 'Identifier') {
      return SimpleTransform.nodeWith(node, { name: 'y' });
    }
    return node;
  },
});
const keys: ReadonlyArray<string> = getVisitorKeys(transformed);
const arr: Array<number> = astArrayMutationHelpers.insertInArray([1, 2], 1, [3]);
const cloned: Program = astNodeMutationHelpers.deepCloneNode(transformed);
mutateESTreeASTForPrettier(cloned, FlowVisitorKeys, '3.10.0');
const stripped: Program = Transforms.stripFlowTypes(cloned);
const babelStripped: Program = Transforms.stripFlowTypesForBabel(stripped);
const enummed: Program = Transforms.transformEnumSyntax(babelStripped);
const comped: Program = Transforms.transformComponentSyntax(enummed);
const recced: Program = Transforms.transformRecordSyntax(comped);
const matched: Program = Transforms.transformMatchSyntax(recced);

void [maybe, estreeCommentsLen, srcType, hasTokens, hasKey, checkParam, keys, arr, matched];
