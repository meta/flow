/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {
  Comment,
  Position,
  SourceLocation,
  Token,
  VisitorKeysType,
} from '../generated/ast';

export interface LineLocator {
  posAt(offset: number): Position;
  locFor(start: number, end: number): SourceLocation;
}

export function buildLineStarts(sourceText: string): Array<number> {
  const starts: Array<number> = [0];
  const len = sourceText.length;
  for (let i = 0; i < len; i++) {
    const ch = sourceText.charCodeAt(i);
    if (ch === 10) {
      starts.push(i + 1);
    } else if (ch === 13) {
      if (i + 1 < len && sourceText.charCodeAt(i + 1) === 10) {
        i++;
      }
      starts.push(i + 1);
    } else if (ch === 0x2028 || ch === 0x2029) {
      starts.push(i + 1);
    }
  }
  return starts;
}

export function createLineLocator(
  sourceText: string,
  sourceFilename: string | null,
): LineLocator {
  const starts = buildLineStarts(sourceText);
  const numLines = starts.length;
  const source = typeof sourceFilename === 'string' ? sourceFilename : null;
  let curLine = 0;
  let curStart = 0;
  let nextStart = numLines > 1 ? starts[1] : 0x7fffffff;

  function posAt(offset: number): Position {
    if (offset >= curStart && offset < nextStart) {
      return { line: curLine + 1, column: offset - curStart };
    }
    if (offset >= nextStart && curLine + 1 < numLines) {
      const nextLine = curLine + 1;
      const afterNext = nextLine + 1 < numLines ? starts[nextLine + 1] : 0x7fffffff;
      if (offset < afterNext) {
        curLine = nextLine;
        curStart = nextStart;
        nextStart = afterNext;
        return { line: curLine + 1, column: offset - curStart };
      }
    }
    let lo = 0;
    let hi = numLines - 1;
    while (lo < hi) {
      const mid = (lo + hi + 1) >> 1;
      if (starts[mid] <= offset) {
        lo = mid;
      } else {
        hi = mid - 1;
      }
    }
    curLine = lo;
    curStart = starts[lo];
    nextStart = lo + 1 < numLines ? starts[lo + 1] : 0x7fffffff;
    return { line: lo + 1, column: offset - curStart };
  }

  function locFor(start: number, end: number): SourceLocation {
    return {
      source,
      start: posAt(start),
      end: posAt(end),
    };
  }

  return { posAt, locFor };
}

/**
 * Attach own `.loc` objects to every AST node, comment, token, and interpreter
 * using a single-pass cursor over `lineStarts`.
 */
export function attachLocations(
  root: unknown,
  comments: ReadonlyArray<Comment> | null | undefined,
  tokens: ReadonlyArray<Token> | null | undefined,
  visitorKeys: VisitorKeysType,
  locator: LineLocator,
  babelMode: boolean,
): void {
  function walk(node: unknown): void {
    if (node === null || node === undefined || typeof node !== 'object') {
      return;
    }
    const rec = node as Record<string, unknown>;
    if (typeof rec.start === 'number' && typeof rec.end === 'number') {
      const loc = locator.locFor(rec.start, rec.end);
      if (babelMode && rec.type === 'Identifier' && typeof rec.name === 'string') {
        loc.identifierName = rec.name;
      }
      rec.loc = loc;
    }
    const nodeType = rec.type;
    if (typeof nodeType !== 'string') {
      return;
    }
    const keys = visitorKeys[nodeType];
    if (keys === undefined) {
      return;
    }
    for (let i = 0; i < keys.length; i++) {
      const child = rec[keys[i]];
      if (child === null || child === undefined) {
        continue;
      }
      if (Array.isArray(child)) {
        for (let j = 0; j < child.length; j++) {
          walk(child[j]);
        }
      } else if (typeof child === 'object') {
        walk(child);
      }
    }
  }

  walk(root);

  if (comments != null) {
    for (let i = 0; i < comments.length; i++) {
      const c = comments[i];
      c.loc = locator.locFor(c.start, c.end);
    }
  }

  if (tokens != null) {
    for (let i = 0; i < tokens.length; i++) {
      const t = tokens[i];
      t.loc = locator.locFor(t.start, t.end);
    }
  }
}
