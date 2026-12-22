/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {
  Comment,
  ESNode,
  Program,
  Range,
  VisitorKeysType,
} from '../generated/ast';
import { SimpleTraverser, getVisitorKeys, isNode } from './traverse';

function assertArrayBounds<T>(array: ReadonlyArray<T>, index: number): void {
  if (index < 0 || index >= array.length) {
    throw new Error(
      `Invalid Mutation: Tried to mutate an elements array with an out of bounds index. Index: ${index}, Array Size: ${array.length}`,
    );
  }
}

function arrayIsEqual(
  a1: ReadonlyArray<unknown>,
  a2: ReadonlyArray<unknown>,
): boolean {
  if (a1 === a2) {
    return true;
  }
  if (a1.length !== a2.length) {
    return false;
  }
  for (let i = 0; i < a1.length; i++) {
    if (a1[i] !== a2[i]) {
      return false;
    }
  }
  return true;
}

function insertInArray<T>(
  array: ReadonlyArray<T>,
  index: number,
  elements: ReadonlyArray<T>,
): Array<T> {
  if (index === array.length) {
    return array.concat(elements);
  }
  assertArrayBounds(array, index);
  return array.slice(0, index).concat(elements).concat(array.slice(index));
}

function removeFromArray<T>(array: ReadonlyArray<T>, index: number): Array<T> {
  assertArrayBounds(array, index);
  return [...array.slice(0, index), ...array.slice(index + 1)];
}

function replaceInArray<T>(
  array: ReadonlyArray<T>,
  index: number,
  elements: ReadonlyArray<T>,
): Array<T> {
  assertArrayBounds(array, index);
  return array
    .slice(0, index)
    .concat(elements)
    .concat(array.slice(index + 1));
}

export const astArrayMutationHelpers = {
  arrayIsEqual,
  insertInArray,
  removeFromArray,
  replaceInArray,
};

type ParentKeyLookup =
  | { readonly type: 'single'; readonly node: ESNode; readonly key: string }
  | {
      readonly type: 'array';
      readonly node: ESNode;
      readonly key: string;
      readonly targetIndex: number;
    };

function getParentKey(
  target: ESNode,
  parent: ESNode,
  visitorKeys?: VisitorKeysType | null,
): ParentKeyLookup {
  if (parent == null) {
    throw new Error(`Expected parent node to be set on "${target.type}"`);
  }
  const keys = getVisitorKeys(parent, visitorKeys);
  const parentRec = parent as unknown as Record<string, unknown>;
  for (let k = 0; k < keys.length; k++) {
    const key = keys[k];
    const value = parentRec[key];
    if (isNode(value)) {
      if (value === target) {
        return { type: 'single', node: parent, key };
      }
    } else if (Array.isArray(value)) {
      for (let i = 0; i < value.length; i++) {
        if (value[i] === target) {
          return { type: 'array', node: parent, key, targetIndex: i };
        }
      }
    }
  }
  throw new Error(
    `Expected to find the ${target.type} as a direct child of the ${parent.type}.`,
  );
}

function replaceNodeOnParent(
  originalNode: ESNode,
  originalNodeParent: ESNode,
  nodeToReplaceWith: ESNode | ReadonlyArray<ESNode>,
  visitorKeys?: VisitorKeysType | null,
): void {
  const replacementParent = getParentKey(
    originalNode,
    originalNodeParent,
    visitorKeys,
  );
  const parentRec = replacementParent.node as unknown as Record<string, unknown>;
  if (replacementParent.type === 'array') {
    const existing = parentRec[replacementParent.key] as ReadonlyArray<ESNode>;
    parentRec[replacementParent.key] = replaceInArray(
      existing,
      replacementParent.targetIndex,
      Array.isArray(nodeToReplaceWith) ? nodeToReplaceWith : [nodeToReplaceWith],
    );
  } else {
    if (Array.isArray(nodeToReplaceWith)) {
      throw new Error(
        `Cannot insert array into non-array parent type: ${replacementParent.node.type}`,
      );
    }
    parentRec[replacementParent.key] = nodeToReplaceWith;
  }
}

function removeNodeOnParent(
  originalNode: ESNode,
  originalNodeParent: ESNode,
  visitorKeys?: VisitorKeysType | null,
): void {
  const replacementParent = getParentKey(
    originalNode,
    originalNodeParent,
    visitorKeys,
  );
  const parentRec = replacementParent.node as unknown as Record<string, unknown>;
  if (replacementParent.type === 'array') {
    const existing = parentRec[replacementParent.key] as ReadonlyArray<ESNode>;
    parentRec[replacementParent.key] = removeFromArray(
      existing,
      replacementParent.targetIndex,
    );
  } else {
    parentRec[replacementParent.key] = null;
  }
}

function setParentPointersInDirectChildren(
  node: ESNode,
  visitorKeys?: VisitorKeysType | null,
): void {
  const keys = getVisitorKeys(node, visitorKeys);
  const rec = node as unknown as Record<string, unknown>;
  for (let i = 0; i < keys.length; i++) {
    const child = rec[keys[i]];
    if (isNode(child)) {
      (child as { parent?: ESNode | null }).parent = node;
    } else if (Array.isArray(child)) {
      for (let j = 0; j < child.length; j++) {
        const item: unknown = child[j];
        if (item != null && typeof item === 'object') {
          (item as { parent?: ESNode | null }).parent = node;
        }
      }
    }
  }
}

function updateAllParentPointers(
  node: ESNode,
  visitorKeys?: VisitorKeysType | null,
): void {
  SimpleTraverser.traverse(node, {
    enter(cur, parent) {
      (cur as { parent?: ESNode | null }).parent = parent ?? null;
    },
    leave() {},
    visitorKeys,
  });
}

function nodeWith<T extends ESNode>(
  node: T,
  overrideProps: Partial<T>,
  visitorKeys?: VisitorKeysType | null,
): T {
  const nodeRec = node as unknown as Record<string, unknown>;
  const entries = Object.entries(overrideProps);
  const willBeUnchanged = entries.every(([key, value]) => {
    if (Array.isArray(value)) {
      const existing = nodeRec[key];
      return Array.isArray(existing) ? arrayIsEqual(existing, value) : false;
    }
    return nodeRec[key] === value;
  });
  if (willBeUnchanged) {
    return node;
  }
  const newNode: T = { ...node, ...overrideProps };
  setParentPointersInDirectChildren(newNode, visitorKeys);
  return newNode;
}

function shallowCloneNode<T extends ESNode>(
  node: T,
  visitorKeys?: VisitorKeysType | null,
): T {
  const newNode: T = { ...node };
  setParentPointersInDirectChildren(newNode, visitorKeys);
  return newNode;
}

function cloneValue(val: unknown): unknown {
  if (val === null || typeof val !== 'object') {
    return val;
  }
  if (val instanceof RegExp) {
    return new RegExp(val.source, val.flags);
  }
  if (Array.isArray(val)) {
    const arr: Array<unknown> = new Array(val.length);
    for (let i = 0; i < val.length; i++) {
      arr[i] = cloneValue(val[i]);
    }
    return arr;
  }
  const out: Record<string, unknown> = {};
  const rec = val as Record<string, unknown>;
  const keys = Object.keys(rec);
  for (let i = 0; i < keys.length; i++) {
    const k = keys[i];
    if (k === 'parent') {
      continue;
    }
    out[k] = cloneValue(rec[k]);
  }
  return out;
}

function deepCloneNode<T extends ESNode>(
  node: T,
  visitorKeys?: VisitorKeysType | null,
): T {
  const clone = cloneValue(node) as T;
  updateAllParentPointers(clone, visitorKeys);
  return clone;
}

export const astNodeMutationHelpers = {
  replaceNodeOnParent,
  removeNodeOnParent,
  setParentPointersInDirectChildren,
  updateAllParentPointers,
  nodeWith,
  shallowCloneNode,
  deepCloneNode,
};

export type TransformCallback = (
  node: ESNode,
) => ESNode | ReadonlyArray<ESNode> | null;

export interface TransformOptions {
  readonly transform: TransformCallback;
  readonly visitorKeys?: VisitorKeysType | null;
}

function setParentPointer(
  node: ESNode | ReadonlyArray<ESNode>,
  parent: ESNode | null | undefined,
): void {
  if (parent != null) {
    if (Array.isArray(node)) {
      for (let i = 0; i < node.length; i++) {
        (node[i] as { parent?: ESNode | null }).parent = parent;
      }
    } else {
      (node as { parent?: ESNode | null }).parent = parent;
    }
  }
}

function isNodeArray(
  val: ESNode | ReadonlyArray<ESNode>,
): val is ReadonlyArray<ESNode> {
  return Array.isArray(val);
}

export class SimpleTransform {
  transform(rootNode: ESNode, options: TransformOptions): ESNode | null {
    let resultRootNode: ESNode | null = rootNode;
    SimpleTraverser.traverse(rootNode, {
      enter: (node, parent) => {
        setParentPointer(node, parent);
        const resultNode = options.transform(node);
        if (resultNode !== node) {
          let traversedResultNode: ESNode | ReadonlyArray<ESNode> | null = null;
          if (resultNode != null) {
            setParentPointer(resultNode, parent);
            if (isNodeArray(resultNode)) {
              const items: Array<ESNode> = [];
              for (let i = 0; i < resultNode.length; i++) {
                const transformed = this.transform(resultNode[i], options);
                if (transformed != null) {
                  items.push(transformed);
                }
              }
              traversedResultNode = items;
            } else {
              traversedResultNode = this.transform(resultNode, options);
            }
          }

          if (parent == null) {
            if (node !== rootNode) {
              throw new Error(
                'SimpleTransform infra error: Parent not set on non root node, this should not be possible',
              );
            }
            if (traversedResultNode != null && isNodeArray(traversedResultNode)) {
              throw new Error(
                'SimpleTransform: invalid array result for root node',
              );
            }
            resultRootNode = traversedResultNode;
          } else if (traversedResultNode == null) {
            removeNodeOnParent(node, parent, options.visitorKeys);
          } else {
            replaceNodeOnParent(
              node,
              parent,
              traversedResultNode,
              options.visitorKeys,
            );
            setParentPointer(traversedResultNode, parent);
          }

          throw SimpleTraverser.Skip;
        }
      },
      leave() {},
      visitorKeys: options.visitorKeys,
    });
    return resultRootNode;
  }

  static transform(node: ESNode, options: TransformOptions): ESNode | null {
    return new SimpleTransform().transform(node, options);
  }

  static transformProgram(program: Program, options: TransformOptions): Program {
    const result = SimpleTransform.transform(program, options);
    if (result?.type === 'Program') {
      return result;
    }
    throw new Error('SimpleTransform.transformProgram: Expected program node.');
  }

  static nodeWith<T extends ESNode>(
    node: T,
    overrideProps: Partial<T>,
    visitorKeys?: VisitorKeysType | null,
  ): T {
    return nodeWith(node, overrideProps, visitorKeys);
  }
}

interface NodeWithOptionalComments {
  comments?: ReadonlyArray<Comment>;
}

function transformChainExpression(
  node: ESNode,
  comments?: ReadonlyArray<Comment>,
): ESNode {
  if (comments != null) {
    const target = node as unknown as NodeWithOptionalComments;
    target.comments = comments.concat(target.comments ?? []);
  }
  switch (node.type) {
    case 'CallExpression':
      return {
        ...node,
        type: 'OptionalCallExpression',
        callee: transformChainExpression(node.callee) as typeof node.callee,
      } as unknown as ESNode;
    case 'MemberExpression':
      return {
        ...node,
        type: 'OptionalMemberExpression',
        object: transformChainExpression(node.object) as typeof node.object,
      } as unknown as ESNode;
  }
  return node;
}

export function mutateESTreeASTForPrettier(
  rootNode: Program,
  visitorKeys?: VisitorKeysType | null,
  prettierVersion?: string,
): void {
  SimpleTransform.transform(rootNode, {
    transform(node) {
      if (node.type === 'ChainExpression') {
        const withComments = node as unknown as NodeWithOptionalComments;
        return transformChainExpression(node.expression, withComments.comments);
      }

      if (node.type === 'ImportSpecifier') {
        if (
          node.imported.type === 'Identifier' &&
          node.local.type === 'Identifier' &&
          node.local.name === node.imported.name
        ) {
          if (node.local.range == null) {
            node.local.range = [0, 0];
          }
          node.imported.range = [node.local.range[0], node.local.range[1]] as Range;
        }
        return node;
      }

      if (node.type === 'ExportSpecifier') {
        if (
          node.exported.type === 'Identifier' &&
          node.local.type === 'Identifier' &&
          node.local.name === node.exported.name
        ) {
          if (node.local.range == null) {
            node.local.range = [0, 0];
          }
          node.exported.range = [node.local.range[0], node.local.range[1]] as Range;
        }
        return node;
      }

      return node;
    },
    visitorKeys,
  });

  // Strip all `.parent` pointers after `SimpleTransform` finishes so replaced
  // nodes (e.g. `ChainExpression` -> `OptionalCallExpression`) cannot leak `.parent`.
  SimpleTraverser.traverse(rootNode, {
    enter(node) {
      const rec = node as { parent?: unknown };
      if (rec.parent !== undefined) {
        delete rec.parent;
      }
    },
    leave() {},
    visitorKeys,
  });

  if (prettierVersion != null) {
    const [major, minor] = prettierVersion.split('.').map(Number);
    if (major > 3 || (major === 3 && minor >= 10)) {
      return;
    }
  }

  SimpleTraverser.traverse(rootNode, {
    enter() {},
    leave(node) {
      switch (node.type) {
        case 'TSTypeReference':
        case 'TSInterfaceHeritage':
        case 'TSClassImplements': {
          const rec = node as unknown as Record<string, unknown>;
          if (!Object.prototype.hasOwnProperty.call(rec, 'typeArguments')) {
            break;
          }
          rec.typeParameters = rec.typeArguments;
          delete rec.typeArguments;
          break;
        }
      }
    },
    visitorKeys,
  });
}
