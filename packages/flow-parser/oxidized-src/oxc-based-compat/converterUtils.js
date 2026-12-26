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

import type {
  BlockComment,
  Comment,
  InterpreterDirective,
  LineComment,
  Program,
  Range,
  SourceLocation,
  Token,
  Variance,
} from 'flow-estree';
import type {
  OxcBlockComment,
  OxcCallableSignature,
  OxcClassBase,
  OxcComment,
  OxcExportAllDeclaration,
  OxcExportDefaultDeclaration,
  OxcExportNamedDeclaration,
  OxcFlowComponentDeclaration,
  OxcFlowComponentType,
  OxcFlowDeclareClass,
  OxcFlowDeclareFunction,
  OxcFlowFunctionType,
  OxcFlowMatchExpressionCase,
  OxcFlowMatchStatementCase,
  OxcFlowObjectTypeIndexer,
  OxcFlowOpaqueTypeDeclaration,
  OxcFlowRendersType,
  OxcFunctionLike,
  OxcIdentifier,
  OxcImportDeclaration,
  OxcLiteral,
  OxcNode,
  OxcPrivateIdentifier,
  OxcProgram,
  OxcSpan,
  OxcTSClassImplements,
  OxcTSEnumDeclaration,
  OxcTSImportEqualsDeclaration,
  OxcTSIndexSignature,
  OxcTSInterfaceDeclaration,
  OxcTSInterfaceHeritage,
  OxcTSMappedType,
  OxcTSModuleDeclaration,
  OxcTSParameterProperty,
  OxcTSTypeAliasDeclaration,
  OxcTSTypeAnnotation,
  OxcTSTypeParameter,
  OxcTSTypeParameterDeclaration,
  OxcTSTypeParameterInstantiation,
  OxcToken,
  OxcVariableDeclaration,
} from './OxcAST';

export type RawNode = {[key: string]: unknown};
export type TrimmedSpan = Readonly<{loc: SourceLocation, range: Range}>;

export interface ConverterContext {
  readonly sourceText: string;
  readonly isTsFile: boolean;
  inAmbient: boolean;
  convertProgram(program: OxcProgram): Program;
  convertStatementList(stmts: ReadonlyArray<OxcNode>): Array<RawNode>;
  convertNode(node: OxcNode): RawNode;
  convertIdentifier(node: OxcIdentifier): RawNode;
  convertPrivateIdentifier(node: OxcPrivateIdentifier): RawNode;
  convertLiteral(node: OxcLiteral, decodeJsx: boolean): RawNode;
  convertTypeNode(node: OxcNode): RawNode;
  convertTypeAnnotation(node: OxcTSTypeAnnotation): RawNode;
  convertTypeParameterDeclaration(node: OxcTSTypeParameterDeclaration): RawNode;
  convertTypeParameter(p: OxcTSTypeParameter, isInfer?: boolean): RawNode;
  convertTypeParameterInstantiation(
    node: OxcTSTypeParameterInstantiation,
  ): RawNode;
  convertInterfaceExtends(node: OxcTSInterfaceHeritage): RawNode;
  convertClassImplements(node: OxcTSClassImplements): RawNode;
  convertExprToTypeIdentifier(node: OxcNode): RawNode;
  convertTSTypeName(node: OxcNode): RawNode;
  convertRendersType(node: OxcFlowRendersType): RawNode;
  convertTupleElement(el: OxcNode): RawNode;
  isInexactTuple(node: OxcSpan, elems: ReadonlyArray<OxcNode>): boolean;
  convertMappedType(node: OxcTSMappedType): RawNode;
  convertFlowFunctionType(node: OxcFlowFunctionType): RawNode;
  convertAnonymousIdentToType(p: OxcIdentifier): RawNode;
  convertCallableToFunctionType(
    node: OxcCallableSignature,
    span?: TrimmedSpan,
  ): RawNode;
  convertCallableToHookType(node: OxcCallableSignature): RawNode;
  convertFlowComponentType(node: OxcFlowComponentType): RawNode;
  detectPropertyVariance(
    node: OxcSpan,
    scanFrom: number,
    keyStart: number,
    isReadonly: boolean,
    isWriteonly: boolean,
  ): RawNode | null;
  convertComputedKeyToFlowType(node: OxcNode): RawNode;
  convertObjectTypeFromMembers(
    members: ReadonlyArray<OxcNode>,
    container: OxcSpan,
    exact: boolean,
    inexact: boolean,
  ): RawNode;
  convertTSIndexSignature(member: OxcTSIndexSignature): RawNode;
  convertFlowObjectTypeIndexer(member: OxcFlowObjectTypeIndexer): RawNode;
  convertVariableDeclaration(
    node: OxcVariableDeclaration,
    inDeclareExport: boolean,
  ): RawNode;
  convertFunction(node: OxcFunctionLike): RawNode;
  convertTSDeclareFunction(
    node: OxcFunctionLike,
    inDeclareExport: boolean,
  ): RawNode;
  convertFlowDeclareFunction(
    node: OxcFlowDeclareFunction,
    inDeclareExport: boolean,
  ): RawNode;
  convertFlowHookDeclaration(
    node: OxcFunctionLike,
    inExplicitDeclareExport: boolean,
  ): RawNode;
  convertFlowComponentDeclaration(
    node: OxcFlowComponentDeclaration,
    forceDeclare: boolean,
  ): RawNode;
  convertClass(
    node: OxcClassBase,
    inDeclareExport: boolean,
    allowAmbient?: boolean,
  ): RawNode;
  convertFlowDeclareClass(
    node: OxcFlowDeclareClass,
    forceImplicit: boolean,
  ): RawNode;
  convertClassElement(member: OxcNode): RawNode;
  convertParameterProperty(node: OxcTSParameterProperty): RawNode;
  convertRecordDeclaration(node: OxcClassBase): RawNode;
  convertEnumDeclaration(
    node: OxcTSEnumDeclaration,
    forceDeclare: boolean,
  ): RawNode;
  convertTypeAliasDeclaration(
    node: OxcTSTypeAliasDeclaration,
    inDeclareExport: boolean,
  ): RawNode;
  convertOpaqueTypeDeclaration(
    node: OxcFlowOpaqueTypeDeclaration,
    forceDeclare: boolean,
  ): RawNode;
  convertInterfaceDeclaration(
    node: OxcTSInterfaceDeclaration,
    inDeclareExport: boolean,
  ): RawNode;
  convertModuleDeclaration(
    node: OxcTSModuleDeclaration,
    inDeclareExport?: boolean,
  ): RawNode;
  convertImportDeclaration(node: OxcImportDeclaration): RawNode;
  convertImportEqualsDeclaration(
    node: OxcTSImportEqualsDeclaration,
    isExport: boolean,
    outerSpan?: OxcSpan,
  ): RawNode;
  convertExportNamedDeclaration(node: OxcExportNamedDeclaration): RawNode;
  convertExportDefaultDeclaration(node: OxcExportDefaultDeclaration): RawNode;
  convertExportAllDeclaration(node: OxcExportAllDeclaration): RawNode;
  convertMatchCase(
    node: OxcFlowMatchExpressionCase | OxcFlowMatchStatementCase,
    caseType: 'MatchExpressionCase' | 'MatchStatementCase',
  ): RawNode;
  convertMatchPattern(node: OxcNode): RawNode;
}

export function isAmbientFilename(filename: ?string): boolean {
  if (typeof filename !== 'string' || filename.length === 0) {
    return false;
  }
  return /\.d\.[cm]?ts$/i.test(filename);
}

export function isTypeScriptFilename(filename: ?string): boolean {
  if (typeof filename !== 'string' || filename.length === 0) {
    return false;
  }
  return /\.[cm]?tsx?$/i.test(filename);
}

export function startsWithWord(
  sourceText: string,
  start: number,
  word: string,
): boolean {
  if (!sourceText.startsWith(word, start)) {
    return false;
  }
  const next = sourceText.charCodeAt(start + word.length);
  if (Number.isNaN(next)) {
    return true;
  }
  return !(
    (next >= 48 && next <= 57) ||
    (next >= 65 && next <= 90) ||
    (next >= 97 && next <= 122) ||
    next === 95 ||
    next === 36
  );
}

export function skipWsAndComments(
  sourceText: string,
  pos: number,
  end: number,
): number {
  let i = pos;
  while (i < end) {
    const ch = sourceText.charCodeAt(i);
    if (
      ch === 32 ||
      ch === 9 ||
      ch === 10 ||
      ch === 13 ||
      ch === 12 ||
      ch === 11 ||
      ch === 0xa0 ||
      ch === 0xfeff ||
      ch === 0x2028 ||
      ch === 0x2029
    ) {
      i++;
      continue;
    }
    if (ch === 47 && i + 1 < end) {
      const next = sourceText.charCodeAt(i + 1);
      if (next === 47) {
        i += 2;
        while (i < end) {
          const lc = sourceText.charCodeAt(i);
          if (lc === 10 || lc === 13 || lc === 0x2028 || lc === 0x2029) {
            break;
          }
          i++;
        }
        continue;
      }
      if (next === 42) {
        const close = sourceText.indexOf('*/', i + 2);
        i = close >= 0 && close + 2 <= end ? close + 2 : end;
        continue;
      }
    }
    break;
  }
  return i;
}

export function skipBackwardWsAndComments(
  sourceText: string,
  pos: number,
  minStart: number,
): number {
  let i = minStart;
  let lastEnd = minStart;
  let braceDepth = 0;
  const templateBraceDepths: Array<number> = [];
  let inTemplateChunk = false;

  while (i < pos) {
    if (inTemplateChunk) {
      const c = sourceText.charCodeAt(i);
      if (c === 92) {
        i = Math.min(i + 2, pos);
        lastEnd = i;
        continue;
      }
      if (c === 96) {
        i++;
        lastEnd = i;
        inTemplateChunk = false;
        continue;
      }
      if (c === 36 && i + 1 < pos && sourceText.charCodeAt(i + 1) === 123) {
        templateBraceDepths.push(braceDepth);
        braceDepth++;
        i += 2;
        lastEnd = i;
        inTemplateChunk = false;
        continue;
      }
      i++;
      lastEnd = i;
      continue;
    }

    const next = skipWsAndComments(sourceText, i, pos);
    if (next >= pos) {
      break;
    }
    i = next;
    const ch = sourceText.charCodeAt(i);
    if (ch === 34 || ch === 39) {
      const quote = ch;
      i++;
      while (i < pos) {
        const c = sourceText.charCodeAt(i);
        if (c === 92) {
          i += 2;
          continue;
        }
        if (c === quote) {
          i++;
          break;
        }
        i++;
      }
      lastEnd = Math.min(i, pos);
      continue;
    }
    if (ch === 96) {
      i++;
      lastEnd = i;
      inTemplateChunk = true;
      continue;
    }
    if (ch === 123) {
      braceDepth++;
    } else if (ch === 125 && braceDepth > 0) {
      braceDepth--;
      if (
        templateBraceDepths.length > 0 &&
        templateBraceDepths[templateBraceDepths.length - 1] === braceDepth
      ) {
        templateBraceDepths.pop();
        i++;
        lastEnd = i;
        inTemplateChunk = true;
        continue;
      }
    }
    i++;
    lastEnd = i;
  }
  return lastEnd;
}

export function skipClosingParensWsComments(
  sourceText: string,
  pos: number,
  end: number,
): number {
  let i = skipWsAndComments(sourceText, pos, end);
  while (i < end && sourceText.charCodeAt(i) === 41) {
    i = skipWsAndComments(sourceText, i + 1, end);
  }
  return i;
}

export function locOf(node: OxcSpan): SourceLocation {
  // $FlowExpectedError[incompatible-type] - OxcSourceLocation carries `{source, start, end}` matching Flow-ESTree
  return node.loc;
}

export function rangeOf(node: OxcSpan): Range {
  return node.range;
}

export function subspanLoc(
  sourceText: string,
  anchor: OxcSpan,
  subStart: number,
  subEnd: number,
): SourceLocation {
  if (subStart < anchor.start || subEnd > anchor.end || subStart > subEnd) {
    return locOf(anchor);
  }
  let line = anchor.loc.start.line;
  let column = anchor.loc.start.column;
  let i = anchor.start;
  const advance = (to: number) => {
    while (i < to) {
      const ch = sourceText.charCodeAt(i);
      if (ch === 13) {
        line++;
        column = 0;
        if (i + 1 < to && sourceText.charCodeAt(i + 1) === 10) {
          i++;
        }
      } else if (ch === 10 || ch === 0x2028 || ch === 0x2029) {
        line++;
        column = 0;
      } else {
        column++;
      }
      i++;
    }
  };
  advance(subStart);
  const start = {line, column};
  advance(subEnd);
  const end = {line, column};
  // $FlowExpectedError[incompatible-type] - SourceLocation matches Flow-ESTree
  return {
    source: anchor.loc.source,
    start,
    end,
  };
}

export function makeVariance(
  kind: Variance['kind'],
  loc: SourceLocation,
  range: Range,
): RawNode {
  return {
    type: 'Variance',
    loc,
    kind,
    range,
  };
}

export function makeVarianceAt(
  sourceText: string,
  anchor: OxcSpan,
  kind: Variance['kind'],
  subStart: number,
  subEnd: number,
): RawNode {
  return makeVariance(kind, subspanLoc(sourceText, anchor, subStart, subEnd), [
    subStart,
    subEnd,
  ]);
}

export function makeIdent(
  name: string,
  loc: SourceLocation,
  range: Range,
  typeAnnotation: RawNode | null = null,
  optional: boolean = false,
): RawNode {
  return {
    type: 'Identifier',
    loc,
    name,
    typeAnnotation,
    optional,
    range,
  };
}

export function trimTrailingMemberSeparator(
  sourceText: string,
  node: OxcSpan,
): TrimmedSpan {
  let end = node.end;
  if (end > node.start) {
    const last = sourceText.charCodeAt(end - 1);
    if (last === 44 || last === 59) {
      end = skipBackwardWsAndComments(sourceText, end - 1, node.start);
    }
  }
  if (end === node.end) {
    return {loc: locOf(node), range: rangeOf(node)};
  }
  return {
    loc: subspanLoc(sourceText, node, node.start, end),
    range: [node.start, end],
  };
}

export function identNameSpan(
  sourceText: string,
  p: OxcIdentifier,
): Readonly<{loc: SourceLocation, range: Range}> {
  if (p.typeAnnotation == null && p.optional !== true) {
    return {loc: locOf(p), range: rangeOf(p)};
  }
  let end = p.typeAnnotation != null ? p.typeAnnotation.start : p.end;
  end = skipBackwardWsAndComments(sourceText, end, p.start);
  if (
    p.optional === true &&
    end > p.start &&
    sourceText.charCodeAt(end - 1) === 63
  ) {
    end = skipBackwardWsAndComments(sourceText, end - 1, p.start);
  }
  if (end <= p.start) {
    end = Math.min(p.start + p.name.length, p.end);
  }
  if (end === p.end) {
    return {loc: locOf(p), range: rangeOf(p)};
  }
  return {
    loc: subspanLoc(sourceText, p, p.start, end),
    range: [p.start, end],
  };
}

export function attachTypeAndOptional(
  ctx: ConverterContext,
  target: RawNode,
  targetOxc: OxcSpan,
  outer: OxcSpan,
  typeAnnotation: ?OxcTSTypeAnnotation,
  optional: boolean,
): void {
  if (typeAnnotation != null) {
    target.typeAnnotation = ctx.convertTypeAnnotation(typeAnnotation);
    target.loc = {
      source: targetOxc.loc.source,
      start: targetOxc.loc.start,
      end: typeAnnotation.loc.end,
    };
    target.range = [targetOxc.start, typeAnnotation.end];
  } else if (optional) {
    const qPos = skipWsAndComments(ctx.sourceText, targetOxc.end, outer.end);
    if (qPos < outer.end && ctx.sourceText.charCodeAt(qPos) === 63) {
      target.loc = subspanLoc(ctx.sourceText, outer, targetOxc.start, qPos + 1);
      target.range = [targetOxc.start, qPos + 1];
    }
  }
  if (optional) {
    target.optional = true;
  }
}

export function isConstTypeReference(node: OxcNode): boolean {
  return (
    node.type === 'TSTypeReference' &&
    node.typeName.type === 'Identifier' &&
    node.typeName.name === 'const' &&
    node.typeArguments == null
  );
}

function isHexDigit(ch: number): boolean {
  return (
    (ch >= 48 && ch <= 57) || (ch >= 65 && ch <= 70) || (ch >= 97 && ch <= 102)
  );
}

// Lenient template-literal escape decoder used only when Oxc returns `cooked: null`
// (tagged templates with invalid escapes such as `\20` or `\u{999999}`).
// `flow-estree` types `TemplateElement.value.cooked` as `string` (never `null`).
export function decodeTemplateCookedLenient(raw: string): string {
  let out = '';
  let i = 0;
  const len = raw.length;
  while (i < len) {
    const ch = raw.charCodeAt(i);
    if (ch === 13) {
      out += '\n';
      if (i + 1 < len && raw.charCodeAt(i + 1) === 10) {
        i += 2;
      } else {
        i++;
      }
      continue;
    }
    if (ch !== 92 || i + 1 >= len) {
      out += raw[i];
      i++;
      continue;
    }
    const next = raw.charCodeAt(i + 1);
    if (next === 13) {
      i += i + 2 < len && raw.charCodeAt(i + 2) === 10 ? 3 : 2;
      continue;
    }
    if (next === 10 || next === 0x2028 || next === 0x2029) {
      i += 2;
      continue;
    }
    switch (next) {
      case 110:
        out += '\n';
        i += 2;
        break;
      case 114:
        out += '\r';
        i += 2;
        break;
      case 116:
        out += '\t';
        i += 2;
        break;
      case 98:
        out += '\b';
        i += 2;
        break;
      case 102:
        out += '\f';
        i += 2;
        break;
      case 118:
        out += '\v';
        i += 2;
        break;
      case 120: {
        if (
          i + 3 < len &&
          isHexDigit(raw.charCodeAt(i + 2)) &&
          isHexDigit(raw.charCodeAt(i + 3))
        ) {
          out += String.fromCharCode(parseInt(raw.slice(i + 2, i + 4), 16));
          i += 4;
        } else {
          out += 'x';
          i += 2;
        }
        break;
      }
      case 117: {
        if (i + 2 < len && raw.charCodeAt(i + 2) === 123) {
          let j = i + 3;
          while (j < len && isHexDigit(raw.charCodeAt(j))) {
            j++;
          }
          if (j > i + 3 && j < len && raw.charCodeAt(j) === 125) {
            const cp = parseInt(raw.slice(i + 3, j), 16);
            out +=
              Number.isFinite(cp) && cp <= 0x10ffff
                ? String.fromCodePoint(cp)
                : '\ufffd';
            i = j + 1;
          } else {
            out += 'u';
            i += 2;
          }
        } else if (
          i + 5 < len &&
          isHexDigit(raw.charCodeAt(i + 2)) &&
          isHexDigit(raw.charCodeAt(i + 3)) &&
          isHexDigit(raw.charCodeAt(i + 4)) &&
          isHexDigit(raw.charCodeAt(i + 5))
        ) {
          out += String.fromCharCode(parseInt(raw.slice(i + 2, i + 6), 16));
          i += 6;
        } else {
          out += 'u';
          i += 2;
        }
        break;
      }
      default: {
        if (next >= 48 && next <= 55) {
          let val = next - 48;
          let j = i + 2;
          if (j < len) {
            const d2 = raw.charCodeAt(j);
            if (d2 >= 48 && d2 <= 55) {
              val = val * 8 + (d2 - 48);
              j++;
              if (next <= 51 && j < len) {
                const d3 = raw.charCodeAt(j);
                if (d3 >= 48 && d3 <= 55) {
                  val = val * 8 + (d3 - 48);
                  j++;
                }
              }
            }
          }
          out += String.fromCharCode(val);
          i = j;
        } else {
          out += raw[i + 1];
          i += 2;
        }
        break;
      }
    }
  }
  return out;
}

export function isSymbolWellKnownComputedKey(key: OxcNode): boolean {
  return (
    key.type === 'MemberExpression' &&
    key.computed !== true &&
    key.object.type === 'Identifier' &&
    key.object.name === 'Symbol' &&
    key.property.type === 'Identifier'
  );
}

export function isAmbientDeclarationNode(node: OxcNode): boolean {
  switch (node.type) {
    case 'TSDeclareFunction':
    case 'FlowDeclareFunction':
    case 'FlowDeclareClass':
    case 'FlowDeclareModuleExports':
    case 'TSTypeAnnotation':
      return true;
    case 'VariableDeclaration':
    case 'FunctionDeclaration':
    case 'FlowHookDeclaration':
    case 'ClassDeclaration':
    case 'TSTypeAliasDeclaration':
    case 'TSInterfaceDeclaration':
    case 'TSEnumDeclaration':
    case 'TSModuleDeclaration':
    case 'FlowOpaqueTypeDeclaration':
    case 'FlowComponentDeclaration':
      return node.declare === true;
    default:
      return false;
  }
}

export function convertBlockComment(c: OxcBlockComment): BlockComment {
  return {
    type: 'Block',
    loc: locOf(c),
    value: c.value,
    range: rangeOf(c),
  };
}

export function convertComment(c: OxcComment): Comment {
  if (c.type === 'Block') {
    return convertBlockComment(c);
  }
  const out: LineComment = {
    type: 'Line',
    loc: locOf(c),
    value: c.value,
    range: rangeOf(c),
  };
  return out;
}

export function convertToken(t: OxcToken): Token {
  return {
    type: t.type,
    loc: locOf(t),
    value: t.value,
    range: rangeOf(t),
  };
}

export function convertInterpreter(
  interp: OxcProgram['interpreter'],
): InterpreterDirective | null {
  if (interp == null) {
    return null;
  }
  // $FlowExpectedError[incompatible-type] - unparented ESTree node returned by parser
  return {
    type: 'InterpreterDirective',
    loc: locOf(interp),
    value: interp.value,
    range: rangeOf(interp),
  };
}
