/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {
  BlockComment,
  DocblockDirectives,
  DocblockMetadata,
  Program,
} from '../generated/ast';

const DIRECTIVE_REGEX = /^\s*@([a-zA-Z0-9_-]+)( +.+)?$/;

export function parseDocblockString(docblock: string): DocblockDirectives {
  const directives: DocblockDirectives = Object.create(null) as DocblockDirectives;
  const lines = docblock.split('\n');
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i].trimStart().replace(/^\* ?/, '').trim();
    if (!line.startsWith('@')) {
      continue;
    }
    const match = DIRECTIVE_REGEX.exec(line);
    if (match === null) {
      continue;
    }
    const name = match[1];
    const value = (match[2] ?? '').trim();
    if (directives[name] !== undefined) {
      directives[name].push(value);
    } else {
      directives[name] = [value];
    }
  }
  return directives;
}

export function getModuleDocblock(program: Program): DocblockMetadata | null {
  if (program === null || typeof program !== 'object' || program.type !== 'Program') {
    return null;
  }
  const comments = program.comments;
  if (!Array.isArray(comments) || comments.length === 0) {
    return null;
  }

  let firstComment: BlockComment | null = null;
  const first = comments[0];
  if (first.type === 'Block') {
    firstComment = first;
  } else if (comments.length > 1) {
    const second = comments[1];
    if (first.type === 'Line' && first.start === 0 && second.type === 'Block') {
      firstComment = second;
    }
  }

  if (firstComment === null) {
    return null;
  }

  if (
    Array.isArray(program.body) &&
    program.body.length > 0 &&
    program.body[0].start < firstComment.start
  ) {
    return null;
  }

  return {
    directives: parseDocblockString(firstComment.value),
    comment: firstComment,
  };
}
