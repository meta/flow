/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type { ESNode, VisitorKeysType } from '../generated/ast';
import { visitorKeys as FlowVisitorKeys } from '../generated/visitorKeys';

export { FlowVisitorKeys };
export type { VisitorKeysType };

export function isNode(thing: unknown): thing is ESNode {
  return (
    typeof thing === 'object' &&
    thing != null &&
    typeof (thing as { type?: unknown }).type === 'string'
  );
}

export function getVisitorKeys<T extends ESNode>(
  node: T,
  visitorKeys?: VisitorKeysType | null,
): ReadonlyArray<string> {
  const keys = (visitorKeys ?? FlowVisitorKeys)[node.type];
  if (keys == null) {
    throw new Error(`No visitor keys found for node type "${node.type}".`);
  }
  return keys;
}

export type TraverserCallback = (
  node: ESNode,
  parent: ESNode | null | undefined,
) => void;

export interface TraverserOptions {
  readonly enter: TraverserCallback;
  readonly leave: TraverserCallback;
  readonly visitorKeys?: VisitorKeysType | null;
}

export const SimpleTraverserSkip: Error = new Error();
export const SimpleTraverserBreak: Error = new Error();

export class SimpleTraverser {
  static Break: Error = SimpleTraverserBreak;
  static Skip: Error = SimpleTraverserSkip;

  traverse(node: ESNode, options: TraverserOptions): void {
    try {
      this._traverse(node, null, options);
    } catch (ex: unknown) {
      if (ex === SimpleTraverserBreak) {
        return;
      }
      throw ex;
    }
  }

  private _traverse(
    node: unknown,
    parent: ESNode | null,
    options: TraverserOptions,
  ): void {
    if (!isNode(node)) {
      return;
    }

    try {
      options.enter(node, parent);
    } catch (ex: unknown) {
      if (ex === SimpleTraverserSkip) {
        return;
      }
      this._setErrorContext(ex, node);
      throw ex;
    }

    const keys = getVisitorKeys(node, options.visitorKeys);
    const rec = node as unknown as Record<string, unknown>;
    for (let i = 0; i < keys.length; i++) {
      const child = rec[keys[i]];
      if (Array.isArray(child)) {
        for (let j = 0; j < child.length; j++) {
          this._traverse(child[j], node, options);
        }
      } else {
        this._traverse(child, node, options);
      }
    }

    try {
      options.leave(node, parent);
    } catch (ex: unknown) {
      if (ex === SimpleTraverserSkip) {
        return;
      }
      this._setErrorContext(ex, node);
      throw ex;
    }
  }

  private _setErrorContext(ex: unknown, node: ESNode): void {
    if (ex != null && typeof ex === 'object') {
      const nodeRec = node as unknown as { range?: unknown; loc?: unknown };
      (ex as Record<string, unknown>).currentNode = {
        type: node.type,
        range: nodeRec.range,
        loc: nodeRec.loc,
      };
    }
  }

  static traverse(node: ESNode, options: TraverserOptions): void {
    new SimpleTraverser().traverse(node, options);
  }
}
