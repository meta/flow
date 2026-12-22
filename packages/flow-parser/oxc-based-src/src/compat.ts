/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {
  BabelComment,
  BabelFile,
  BabelProgram,
  ESNode,
  ExportNamedDeclaration,
  InterpreterDirective,
  ParserError,
  Position,
  Program,
  Statement,
} from '../generated/ast';
import type { ParserOptions } from './options';
import { getModuleDocblock } from './docblock';
import { attachLocations, createLineLocator } from './location';
import type { LineLocator } from './location';
import { getOptions } from './options';
import { Transforms } from './transforms';
import { FlowVisitorKeys } from './traverse';
import { parseRawInternal } from './wasmLoader';

interface SyntaxErrorWithLoc extends SyntaxError {
  loc?: Position;
}

function isTypeOnlyDeclaration(decl: ESNode | null | undefined): boolean {
  if (decl == null) {
    return false;
  }
  const rec = decl as unknown as { declare?: boolean; importKind?: string };
  if (rec.declare === true) {
    return true;
  }
  switch (decl.type) {
    case 'TSInterfaceDeclaration':
    case 'TSTypeAliasDeclaration':
    case 'TSDeclareFunction':
    case 'TSTypeAnnotation':
    case 'FlowOpaqueTypeDeclaration':
    case 'FlowDeclareClass':
    case 'FlowDeclareFunction':
    case 'FlowDeclareModuleExports':
      return true;
    case 'TSImportEqualsDeclaration':
      return rec.importKind === 'type';
    default:
      return false;
  }
}

/**
 * Mirrors `flow-parser`'s `detectSourceType`: walks top-level statements and
 * returns `'module'` only if a value-kind import/export exists. Type-only
 * imports and exports keep `'script'`.
 */
function detectSourceType(program: Program): 'script' | 'module' {
  if (!Array.isArray(program.body)) {
    return 'script';
  }
  for (let i = 0; i < program.body.length; i++) {
    const stmt = program.body[i];
    if (stmt == null) {
      continue;
    }
    switch (stmt.type) {
      case 'TSImportEqualsDeclaration': {
        const rec = stmt as unknown as { isExport?: boolean; importKind?: string };
        if (
          rec.isExport === true &&
          (rec.importKind === 'value' || rec.importKind == null)
        ) {
          return 'module';
        }
        break;
      }
      case 'ImportDeclaration':
        if (
          (stmt.importKind === 'value' || stmt.importKind == null) &&
          (stmt.specifiers.length === 0 ||
            stmt.specifiers.some(
              specifier =>
                specifier.type !== 'ImportSpecifier' ||
                specifier.importKind == null ||
                specifier.importKind === 'value',
            ))
        ) {
          return 'module';
        }
        break;
      case 'ExportDefaultDeclaration':
        if (
          stmt.exportKind !== 'type' &&
          !isTypeOnlyDeclaration(stmt.declaration as ESNode)
        ) {
          return 'module';
        }
        break;
      case 'ExportNamedDeclaration':
        if (stmt.exportKind === 'value' || stmt.exportKind == null) {
          if (stmt.declaration != null) {
            if (!isTypeOnlyDeclaration(stmt.declaration)) {
              return 'module';
            }
          } else if (
            stmt.specifiers.length === 0 ||
            stmt.specifiers.some(
              specifier =>
                specifier.type !== 'ExportSpecifier' ||
                specifier.exportKind == null ||
                specifier.exportKind === 'value',
            )
          ) {
            return 'module';
          }
        }
        break;
      case 'ExportAllDeclaration': {
        const rec = stmt as unknown as { declare?: boolean };
        if (
          (stmt.exportKind === 'value' || stmt.exportKind == null) &&
          rec.declare !== true
        ) {
          return 'module';
        }
        break;
      }
    }
  }
  return 'script';
}

function findExportStarOffset(
  sourceText: string,
  stmtStart: number,
  stmtEnd: number,
): number {
  let i = stmtStart;
  const len = Math.min(stmtEnd, sourceText.length);
  while (i < len) {
    const ch = sourceText.charCodeAt(i);
    if (ch <= 32) {
      i++;
      continue;
    }
    if (ch === 47 && i + 1 < len) {
      const next = sourceText.charCodeAt(i + 1);
      if (next === 42) {
        const close = sourceText.indexOf('*/', i + 2);
        i = close >= 0 ? close + 2 : len;
        continue;
      }
      if (next === 47) {
        i += 2;
        while (
          i < len &&
          sourceText.charCodeAt(i) !== 10 &&
          sourceText.charCodeAt(i) !== 13
        ) {
          i++;
        }
        continue;
      }
    }
    if (ch === 42) {
      return i;
    }
    i++;
  }
  return stmtStart;
}

function adaptExportNamespaceInStatements(
  stmts: Array<Statement>,
  sourceText: string,
  locator: LineLocator,
): void {
  if (!Array.isArray(stmts)) {
    return;
  }
  for (let i = 0; i < stmts.length; i++) {
    const stmt = stmts[i];
    if (stmt == null) {
      continue;
    }
    if (stmt.type === 'ExportAllDeclaration' && stmt.exported != null) {
      const specStart = findExportStarOffset(
        sourceText,
        stmt.start,
        stmt.exported.start,
      );
      const specEnd = stmt.exported.end;
      const replacement: ExportNamedDeclaration = {
        type: 'ExportNamedDeclaration',
        declaration: null,
        specifiers: [
          {
            type: 'ExportNamespaceSpecifier',
            exported: stmt.exported,
            start: specStart,
            end: specEnd,
            range: [specStart, specEnd],
            loc: locator.locFor(specStart, specEnd),
          },
        ],
        source: stmt.source,
        exportKind: stmt.exportKind,
        attributes: stmt.attributes,
        start: stmt.start,
        end: stmt.end,
        range: stmt.range,
        loc: stmt.loc,
      };
      stmts[i] = replacement;
    } else if (
      stmt.type === 'TSModuleDeclaration' &&
      stmt.body != null &&
      stmt.body.type === 'TSModuleBlock'
    ) {
      adaptExportNamespaceInStatements(stmt.body.body, sourceText, locator);
    }
  }
}

function normalizeDefaultExports(program: Program): void {
  if (!Array.isArray(program.body)) {
    return;
  }
  for (let i = 0; i < program.body.length; i++) {
    const stmt = program.body[i];
    if (
      stmt != null &&
      stmt.type === 'ExportDefaultDeclaration' &&
      isTypeOnlyDeclaration(stmt.declaration as ESNode)
    ) {
      stmt.exportKind = 'type';
    }
  }
}

/**
 * `flow-parser`-compatible `parse(code, opts?)` backed directly by
 * `flow_oxc_parser.wasm` via 32-bit linear-memory raw transfer.
 */
export function parse(
  code: string,
  opts: Readonly<ParserOptions & { babel: true }>,
): BabelFile;
export function parse(
  code: string,
  opts?: Readonly<ParserOptions & { babel?: false | undefined }>,
): Program;
export function parse(
  code: string,
  opts?: Readonly<ParserOptions>,
): BabelFile | Program;
export function parse(
  code: string,
  opts?: Readonly<ParserOptions>,
): BabelFile | Program {
  const options = getOptions(opts);
  const filename =
    typeof options.sourceFilename === 'string' ? options.sourceFilename : '';
  const babelMode = options.babel === true;

  const internalOpts = {
    allowReturnOutsideFunction: options.allowReturnOutsideFunction === true,
    flow:
      options.flow === 'all'
        ? ('all' as const)
        : options.enableTypes === false
          ? ('require-pragma' as const)
          : options.flow,
    preserveParens: false,
    sourceType: options.sourceType,
    tokens: options.tokens === true,
  };

  const { data, tokens } = parseRawInternal(filename, code, internalOpts);
  const locator = createLineLocator(code, filename || null);

  if (options.throwOnParseErrors !== false && data.errors.length > 0) {
    const first = data.errors[0];
    const startOffset = first.labels.length > 0 ? first.labels[0].start : 0;
    const pos = locator.posAt(startOffset);
    const err: SyntaxErrorWithLoc = new SyntaxError(
      `${first.message} (${pos.line}:${pos.column})`,
    );
    err.loc = pos;
    throw err;
  }

  const rawProgram = data.program;
  const hashbang = rawProgram.hashbang;
  const interpreter: InterpreterDirective | null =
    hashbang != null
      ? {
          type: 'InterpreterDirective',
          value: hashbang.value,
          start: hashbang.start,
          end: hashbang.end,
          range: [hashbang.start, hashbang.end],
          loc: locator.locFor(hashbang.start, hashbang.end),
        }
      : null;
  delete rawProgram.hashbang;

  let program = rawProgram as unknown as Program;
  program.interpreter = interpreter;

  normalizeDefaultExports(program);

  attachLocations(
    program,
    data.comments,
    tokens,
    FlowVisitorKeys,
    locator,
    babelMode,
  );

  if (options.sourceType === 'script' || options.sourceType === 'module') {
    program.sourceType = options.sourceType;
  } else {
    program.sourceType = detectSourceType(program);
  }

  const formattedErrors: Array<ParserError> = data.errors.map(e => {
    const startOffset = e.labels.length > 0 ? e.labels[0].start : 0;
    const endOffset = e.labels.length > 0 ? e.labels[0].end : startOffset;
    return {
      loc: locator.locFor(startOffset, endOffset),
      message: e.message,
      range: [startOffset, endOffset],
    };
  });

  if (babelMode) {
    if (options.transformOptions?.TransformEnumSyntax?.enable === true) {
      program = Transforms.transformEnumSyntax(program, options);
    }
    adaptExportNamespaceInStatements(program.body, code, locator);
    const babelComments: Array<BabelComment> = data.comments.map(c => ({
      type: c.type === 'Block' ? 'CommentBlock' : 'CommentLine',
      value: c.value,
      loc: c.loc,
      start: c.start,
      end: c.end,
    }));
    const file: BabelFile = {
      type: 'File',
      program: program as BabelProgram,
      comments: babelComments,
      ...(tokens !== null ? { tokens } : {}),
      ...(options.throwOnParseErrors === false ? { errors: formattedErrors } : {}),
      loc: program.loc,
      start: program.start,
      end: program.end,
    };
    return file;
  }

  program.comments = data.comments;
  if (tokens !== null) {
    program.tokens = tokens;
  }
  program.errors = formattedErrors;
  program.docblock = getModuleDocblock(program);

  return program;
}
