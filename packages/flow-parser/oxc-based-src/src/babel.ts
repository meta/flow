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
  Comment,
  InterpreterDirective,
  ParserError,
  Program,
  SourceLocation,
  Span,
  TSEnumDeclaration,
  TSEnumMember,
  Token,
} from '../generated/ast';
import type { LineLocator } from './location';
import type { NormalizedParserOptions } from './options';
import { decodeJsxEntities } from './jsxEntities';

const CUSTOM_ENUM_RUNTIME_SENTINEL = '\0__flow_oxc_enum_runtime__';

export type BabelNode = {
  type: string;
  start?: number;
  end?: number;
  loc?: SourceLocation;
  [key: string]: unknown;
};

interface BabelSpan {
  start: number;
  end: number;
  loc: SourceLocation;
}

const ZERO_LOC: SourceLocation = {
  source: null,
  start: { line: 1, column: 0 },
  end: { line: 1, column: 0 },
};

function spanOf(node: { start?: number; end?: number; loc?: SourceLocation } | null | undefined): BabelSpan {
  return {
    start: node?.start ?? 0,
    end: node?.end ?? 0,
    loc: node?.loc ?? ZERO_LOC,
  };
}

function babelIdent(name: string, sp: BabelSpan): BabelNode {
  return {
    type: 'Identifier',
    name,
    start: sp.start,
    end: sp.end,
    loc: {
      source: sp.loc.source,
      start: sp.loc.start,
      end: sp.loc.end,
      identifierName: name,
    },
  };
}

function babelAnyType(sp: BabelSpan): BabelNode {
  return { type: 'AnyTypeAnnotation', ...sp };
}

function babelTypeAnnotation(innerType: BabelNode, sp: BabelSpan): BabelNode {
  return {
    type: 'TypeAnnotation',
    typeAnnotation: innerType,
    ...sp,
  };
}

function babelSimpleGeneric(name: string, sp: BabelSpan): BabelNode {
  return {
    type: 'GenericTypeAnnotation',
    id: babelIdent(name, sp),
    typeParameters: null,
    ...sp,
  };
}

function babelDeclareVariable(idNode: BabelNode, sp: BabelSpan): BabelNode {
  const idCopy: BabelNode = {
    ...idNode,
    typeAnnotation: babelTypeAnnotation(babelAnyType(sp), sp),
  };
  return {
    type: 'DeclareVariable',
    id: idCopy,
    ...sp,
  };
}

function isObject(v: unknown): v is Record<string, unknown> {
  return typeof v === 'object' && v !== null;
}

function startsWithDeclare(sourceText: string, start: number): boolean {
  return /^declare\b/.test(sourceText.slice(start, start + 8));
}

function isAmbientDecl(decl: Record<string, unknown> | null): boolean {
  if (decl == null) {
    return false;
  }
  return (
    decl.declare === true ||
    decl.type === 'FlowDeclareFunction' ||
    decl.type === 'TSDeclareFunction' ||
    decl.type === 'FlowDeclareClass' ||
    decl.type === 'FlowDeclareModuleExports'
  );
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
        while (i < len) {
          const lc = sourceText.charCodeAt(i);
          if (lc === 10 || lc === 13 || lc === 0x2028 || lc === 0x2029) {
            break;
          }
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

function convertLiteral(node: Record<string, unknown>): BabelNode {
  const sp = spanOf(node as Partial<Span>);
  const raw = typeof node.raw === 'string' ? node.raw : undefined;

  if (isObject(node.regex)) {
    const pattern = String(node.regex.pattern ?? '');
    const flags = String(node.regex.flags ?? '');
    return {
      type: 'RegExpLiteral',
      pattern,
      flags,
      extra: { raw: raw ?? `/${pattern}/${flags}` },
      ...sp,
    };
  }

  if (typeof node.bigint === 'string') {
    return {
      type: 'BigIntLiteral',
      value: node.bigint,
      extra: { rawValue: node.bigint, raw: raw ?? `${node.bigint}n` },
      ...sp,
    };
  }

  const value = node.value;
  if (typeof value === 'string') {
    return {
      type: 'StringLiteral',
      value,
      extra: { rawValue: value, raw: raw ?? JSON.stringify(value) },
      ...sp,
    };
  }
  if (typeof value === 'number') {
    return {
      type: 'NumericLiteral',
      value,
      extra: { rawValue: value, raw: raw ?? String(value) },
      ...sp,
    };
  }
  if (typeof value === 'boolean') {
    return {
      type: 'BooleanLiteral',
      value,
      ...sp,
    };
  }
  return {
    type: 'NullLiteral',
    ...sp,
  };
}

function convertPrivateIdentifier(node: Record<string, unknown>): BabelNode {
  const sp = spanOf(node as Partial<Span>);
  const name = String(node.name ?? '');
  const idLoc: SourceLocation = {
    source: sp.loc.source,
    start: { line: sp.loc.start.line, column: sp.loc.start.column + 1 },
    end: sp.loc.end,
    identifierName: name,
  };
  return {
    type: 'PrivateName',
    id: {
      type: 'Identifier',
      name,
      start: sp.start + 1,
      end: sp.end,
      loc: idLoc,
    },
    ...sp,
  };
}

function extractDirectives(
  stmts: Array<Record<string, unknown>>,
  sourceText: string,
): {
  directives: Array<BabelNode>;
  rest: Array<Record<string, unknown>>;
} {
  const directives: Array<BabelNode> = [];
  let idx = 0;
  while (idx < stmts.length) {
    const stmt = stmts[idx];
    if (
      stmt.type === 'ExpressionStatement' &&
      typeof stmt.directive === 'string' &&
      isObject(stmt.expression) &&
      stmt.expression.type === 'Literal' &&
      typeof stmt.expression.value === 'string'
    ) {
      const exprSp = spanOf(stmt.expression as Partial<Span>);
      const stmtSp = spanOf(stmt as Partial<Span>);
      const raw =
        typeof stmt.expression.raw === 'string'
          ? stmt.expression.raw
          : sourceText.slice(exprSp.start, exprSp.end) || JSON.stringify(stmt.directive);
      const rawValue = raw.length >= 2 ? raw.slice(1, -1) : stmt.directive;
      directives.push({
        type: 'Directive',
        value: {
          type: 'DirectiveLiteral',
          value: stmt.directive,
          extra: { rawValue, raw },
          ...exprSp,
        },
        ...stmtSp,
      });
      idx++;
    } else {
      break;
    }
  }
  return { directives, rest: idx === 0 ? stmts : stmts.slice(idx) };
}

class BabelConverter {
  private readonly sourceText: string;
  private readonly locator: LineLocator;
  private readonly componentSpans: Set<string> | null;
  private readonly hookSpans: Set<string> | null;
  private readonly enumGetRuntime: (() => unknown) | null;

  constructor(
    sourceText: string,
    locator: LineLocator,
    options: NormalizedParserOptions,
    componentSpans: Set<string> | null,
    hookSpans: Set<string> | null,
  ) {
    this.sourceText = sourceText;
    this.locator = locator;
    this.componentSpans = componentSpans;
    this.hookSpans = hookSpans;
    const enumOpts = options.transformOptions?.TransformEnumSyntax;
    this.enumGetRuntime =
      enumOpts?.enable === true && typeof enumOpts.getRuntime === 'function'
        ? enumOpts.getRuntime
        : null;
  }

  convertProgram(program: Program): BabelProgram {
    const rawBody = program.body as unknown as Array<Record<string, unknown>>;
    const { directives, rest } = extractDirectives(rawBody, this.sourceText);
    const body = this.convertStatementList(rest);
    const interp = program.interpreter as InterpreterDirective | null | undefined;
    const babelInterp =
      interp != null
        ? {
            type: 'InterpreterDirective',
            value: interp.value,
            start: interp.start,
            end: interp.end,
            loc: interp.loc,
          }
        : null;
    const sp = spanOf(program);
    return {
      type: 'Program',
      sourceType: program.sourceType,
      interpreter: babelInterp,
      body,
      directives,
      ...sp,
    } as unknown as BabelProgram;
  }

  private convertStatementList(stmts: Array<Record<string, unknown>>): Array<BabelNode> {
    const out: Array<BabelNode> = [];
    for (let i = 0; i < stmts.length; i++) {
      this.convertStatementInto(stmts[i], out);
    }
    return out;
  }

  private convertStatementInto(stmt: Record<string, unknown>, out: Array<BabelNode>): void {
    switch (stmt.type) {
      case 'ExportNamedDeclaration': {
        this.convertExportNamedDeclaration(stmt, out);
        return;
      }

      case 'ExportDefaultDeclaration': {
        this.convertExportDefaultDeclaration(stmt, out);
        return;
      }

      case 'ExportAllDeclaration': {
        this.convertExportAllDeclaration(stmt, out);
        return;
      }

      default: {
        const converted = this.convertNode(stmt);
        if (converted != null) {
          out.push(converted);
        }
      }
    }
  }

  private convertDeclarationForDeclareExport(decl: Record<string, unknown>): BabelNode | null {
    if (decl.type === 'TSTypeAliasDeclaration') {
      const sp = spanOf(decl as Partial<Span>);
      return {
        type: 'TypeAlias',
        id: this.convertNode(decl.id as Record<string, unknown>)!,
        typeParameters: isObject(decl.typeParameters)
          ? this.convertTypeParameterDeclaration(decl.typeParameters)
          : null,
        right: this.convertTypeNode(decl.typeAnnotation as Record<string, unknown>),
        ...sp,
      };
    }
    if (decl.type === 'TSInterfaceDeclaration') {
      const sp = spanOf(decl as Partial<Span>);
      const exts = Array.isArray(decl.extends)
        ? (decl.extends as Array<Record<string, unknown>>).map(e =>
            this.convertHeritage(e, 'InterfaceExtends'),
          )
        : [];
      return {
        type: 'InterfaceDeclaration',
        id: this.convertNode(decl.id as Record<string, unknown>)!,
        typeParameters: isObject(decl.typeParameters)
          ? this.convertTypeParameterDeclaration(decl.typeParameters)
          : null,
        extends: exts,
        body: this.convertObjectTypeFromMembers(
          isObject(decl.body) && Array.isArray(decl.body.body)
            ? (decl.body.body as Array<Record<string, unknown>>)
            : [],
          spanOf(decl.body as Partial<Span>),
          false,
          false,
        ),
        ...sp,
      };
    }
    if (decl.type === 'FlowOpaqueTypeDeclaration') {
      const sp = spanOf(decl as Partial<Span>);
      const superRaw = isObject(decl.legacyUpperBound)
        ? decl.legacyUpperBound
        : isObject(decl.upperBound)
          ? decl.upperBound
          : null;
      return {
        type: 'OpaqueType',
        id: this.convertNode(decl.id as Record<string, unknown>)!,
        typeParameters: isObject(decl.typeParameters)
          ? this.convertTypeParameterDeclaration(decl.typeParameters)
          : null,
        impltype: isObject(decl.implType) ? this.convertTypeNode(decl.implType) : null,
        supertype: superRaw != null ? this.convertTypeNode(superRaw) : null,
        ...sp,
      };
    }
    return this.convertNode(decl);
  }

  private convertExportNamedDeclaration(
    stmt: Record<string, unknown>,
    out: Array<BabelNode>,
  ): void {
    const sp = spanOf(stmt as Partial<Span>);
    const decl = isObject(stmt.declaration) ? stmt.declaration : null;

    const isDeclareExport =
      startsWithDeclare(this.sourceText, sp.start) || isAmbientDecl(decl);
    if (isDeclareExport) {
      if (decl != null) {
        const convertedDecl = this.convertDeclarationForDeclareExport(decl);
        if (convertedDecl != null) {
          out.push({
            type: 'DeclareExportDeclaration',
            default: false,
            declaration: convertedDecl,
            specifiers: [],
            source: null,
            ...sp,
          });
        }
        return;
      }
      const rawSpecs = Array.isArray(stmt.specifiers)
        ? (stmt.specifiers as Array<Record<string, unknown>>)
        : [];
      out.push({
        type: 'DeclareExportDeclaration',
        default: false,
        declaration: null,
        specifiers: rawSpecs.map(s => this.convertExportSpecifier(s, 'value')),
        source: isObject(stmt.source) ? convertLiteral(stmt.source) : null,
        ...sp,
      });
      return;
    }

    const rawSpecs = Array.isArray(stmt.specifiers)
      ? (stmt.specifiers as Array<Record<string, unknown>>)
      : [];
    let exportKind = typeof stmt.exportKind === 'string' ? stmt.exportKind : 'value';
    if (
      decl != null &&
      (decl.type === 'TSTypeAliasDeclaration' ||
        decl.type === 'TSInterfaceDeclaration' ||
        decl.type === 'FlowOpaqueTypeDeclaration')
    ) {
      exportKind = 'type';
    }

    const convertedDecl = decl != null ? this.convertNode(decl) : null;
    const node: BabelNode = {
      type: 'ExportNamedDeclaration',
      declaration: convertedDecl,
      specifiers: rawSpecs.map(s => this.convertExportSpecifier(s, undefined)),
      source: isObject(stmt.source) ? convertLiteral(stmt.source) : null,
      exportKind,
      ...sp,
    };
    this.attachNonEmptyAttributes(stmt, node);
    out.push(node);
  }

  private convertExportSpecifier(
    s: Record<string, unknown>,
    forcedKind: string | undefined,
  ): BabelNode {
    const sp = spanOf(s as Partial<Span>);
    if (s.type === 'ExportNamespaceSpecifier') {
      return {
        type: 'ExportNamespaceSpecifier',
        exported: this.convertNode(s.exported as Record<string, unknown>)!,
        ...sp,
      };
    }
    return {
      type: 'ExportSpecifier',
      local: this.convertNode(s.local as Record<string, unknown>)!,
      exported: this.convertNode(s.exported as Record<string, unknown>)!,
      exportKind:
        forcedKind ??
        (typeof s.exportKind === 'string' ? s.exportKind : 'value'),
      ...sp,
    };
  }

  private convertExportDefaultDeclaration(
    stmt: Record<string, unknown>,
    out: Array<BabelNode>,
  ): void {
    const sp = spanOf(stmt as Partial<Span>);
    const decl = isObject(stmt.declaration) ? stmt.declaration : null;
    if (
      decl != null &&
      (startsWithDeclare(this.sourceText, sp.start) ||
        isAmbientDecl(decl) ||
        decl.type === 'TSTypeAnnotation')
    ) {
      const converted =
        decl.type === 'TSTypeAnnotation'
          ? this.convertTypeNode(decl.typeAnnotation as Record<string, unknown>)
          : decl.type === 'FlowComponentDeclaration'
            ? babelDeclareVariable(
                this.convertNode(decl.id as Record<string, unknown>)!,
                spanOf(decl as Partial<Span>),
              )
            : this.convertDeclarationForDeclareExport(decl);
      if (converted != null) {
        out.push({
          type: 'DeclareExportDeclaration',
          default: true,
          declaration: converted,
          specifiers: [],
          source: null,
          ...sp,
        });
      }
      return;
    }
    const converted = decl != null ? this.convertNode(decl) : null;
    const outNode: BabelNode = {
      type: 'ExportDefaultDeclaration',
      declaration: converted,
      ...sp,
    };
    if (stmt.exportKind === 'type') {
      outNode.exportKind = 'type';
    }
    out.push(outNode);
  }

  private convertExportAllDeclaration(
    stmt: Record<string, unknown>,
    out: Array<BabelNode>,
  ): void {
    const sp = spanOf(stmt as Partial<Span>);
    const source = isObject(stmt.source) ? convertLiteral(stmt.source) : null;
    const exportKind = typeof stmt.exportKind === 'string' ? stmt.exportKind : 'value';
    const isDeclareExport =
      stmt.declare === true || startsWithDeclare(this.sourceText, sp.start);

    if (isObject(stmt.exported)) {
      const expSp = spanOf(stmt.exported as Partial<Span>);
      const specStart = findExportStarOffset(this.sourceText, sp.start, expSp.start);
      const specEnd = expSp.end;
      const nsSpec: BabelNode = {
        type: 'ExportNamespaceSpecifier',
        exported: this.convertNode(stmt.exported)!,
        start: specStart,
        end: specEnd,
        loc: this.locator.locFor(specStart, specEnd),
      };
      if (isDeclareExport) {
        out.push({
          type: 'DeclareExportDeclaration',
          default: false,
          declaration: null,
          specifiers: [nsSpec],
          source,
          ...sp,
        });
        return;
      }
      const node: BabelNode = {
        type: 'ExportNamedDeclaration',
        declaration: null,
        specifiers: [nsSpec],
        source,
        exportKind,
        ...sp,
      };
      this.attachNonEmptyAttributes(stmt, node);
      out.push(node);
      return;
    }

    if (isDeclareExport) {
      out.push({
        type: 'DeclareExportAllDeclaration',
        source,
        exportKind,
        ...sp,
      });
      return;
    }

    const node: BabelNode = {
      type: 'ExportAllDeclaration',
      source,
      exportKind,
      ...sp,
    };
    this.attachNonEmptyAttributes(stmt, node);
    out.push(node);
  }

  private attachNonEmptyAttributes(
    src: Record<string, unknown>,
    dst: BabelNode,
  ): void {
    if (Array.isArray(src.attributes) && src.attributes.length > 0) {
      dst.attributes = src.attributes.map(a =>
        this.convertNode(a as Record<string, unknown>)!,
      );
    }
  }

  private convertBlockStatement(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const rawBody = Array.isArray(node.body)
      ? (node.body as Array<Record<string, unknown>>)
      : [];
    const { directives, rest } = extractDirectives(rawBody, this.sourceText);
    return {
      type: 'BlockStatement',
      body: this.convertStatementList(rest),
      directives,
      ...sp,
    };
  }

  private convertNode(node: Record<string, unknown> | null | undefined): BabelNode | null {
    if (node == null || !isObject(node)) {
      return null;
    }
    const sp = spanOf(node as Partial<Span>);

    switch (node.type) {
      case 'Literal':
        return convertLiteral(node);

      case 'PrivateIdentifier':
        return convertPrivateIdentifier(node);

      case 'Identifier': {
        const name = String(node.name ?? '');
        if (name === CUSTOM_ENUM_RUNTIME_SENTINEL && this.enumGetRuntime !== null) {
          return this.enumGetRuntime() as BabelNode;
        }
        const out: BabelNode = babelIdent(name, sp);
        if (isObject(node.typeAnnotation)) {
          out.typeAnnotation = this.convertTypeAnnotationNode(node.typeAnnotation);
        }
        if (node.optional === true) {
          out.optional = true;
        }
        if (Array.isArray(node.decorators) && node.decorators.length > 0) {
          out.decorators = node.decorators.map(d =>
            this.convertNode(d as Record<string, unknown>)!,
          );
        }
        return out;
      }

      case 'JSXText': {
        const rawText = String(node.value ?? '');
        const decoded = decodeJsxEntities(rawText);
        const raw =
          typeof node.raw === 'string'
            ? node.raw
            : this.sourceText.slice(sp.start, sp.end) || rawText;
        return {
          type: 'JSXText',
          value: decoded,
          extra: { rawValue: decoded, raw },
          ...sp,
        };
      }

      case 'JSXAttribute': {
        let value: BabelNode | null = null;
        if (isObject(node.value)) {
          if (node.value.type === 'Literal' && typeof node.value.value === 'string') {
            const litSp = spanOf(node.value as Partial<Span>);
            const decoded = decodeJsxEntities(node.value.value);
            const raw =
              typeof node.value.raw === 'string'
                ? node.value.raw
                : JSON.stringify(node.value.value);
            value = {
              type: 'StringLiteral',
              value: decoded,
              extra: { rawValue: decoded, raw },
              ...litSp,
            };
          } else {
            value = this.convertNode(node.value);
          }
        }
        return {
          type: 'JSXAttribute',
          name: this.convertNode(node.name as Record<string, unknown>)!,
          value,
          ...sp,
        };
      }

      case 'JSXOpeningElement': {
        const attrs = Array.isArray(node.attributes)
          ? node.attributes.map(a => this.convertNode(a as Record<string, unknown>)!)
          : [];
        return {
          type: 'JSXOpeningElement',
          name: this.convertNode(node.name as Record<string, unknown>)!,
          attributes: attrs,
          selfClosing: node.selfClosing === true,
          ...sp,
        };
      }

      case 'ExpressionStatement':
        return {
          type: 'ExpressionStatement',
          expression: this.convertNode(node.expression as Record<string, unknown>)!,
          ...sp,
        };

      case 'BlockStatement':
        return this.convertBlockStatement(node);

      case 'ObjectExpression': {
        const rawProps = Array.isArray(node.properties)
          ? (node.properties as Array<Record<string, unknown>>)
          : [];
        return {
          type: 'ObjectExpression',
          properties: rawProps.map(p => this.convertObjectExpressionProperty(p)),
          ...sp,
        };
      }

      case 'ObjectPattern': {
        const rawProps = Array.isArray(node.properties)
          ? (node.properties as Array<Record<string, unknown>>)
          : [];
        const out: BabelNode = {
          type: 'ObjectPattern',
          properties: rawProps.map(p => this.convertObjectPatternProperty(p)),
          ...sp,
        };
        if (isObject(node.typeAnnotation)) {
          out.typeAnnotation = this.convertTypeAnnotationNode(node.typeAnnotation);
        }
        if (node.optional === true) {
          out.optional = true;
        }
        if (Array.isArray(node.decorators) && node.decorators.length > 0) {
          out.decorators = node.decorators.map(d =>
            this.convertNode(d as Record<string, unknown>)!,
          );
        }
        return out;
      }

      case 'ArrayPattern': {
        const rawElems = Array.isArray(node.elements) ? node.elements : [];
        const out: BabelNode = {
          type: 'ArrayPattern',
          elements: rawElems.map(e =>
            e == null ? null : this.convertNode(e as Record<string, unknown>),
          ),
          ...sp,
        };
        if (isObject(node.typeAnnotation)) {
          out.typeAnnotation = this.convertTypeAnnotationNode(node.typeAnnotation);
        }
        if (node.optional === true) {
          out.optional = true;
        }
        if (Array.isArray(node.decorators) && node.decorators.length > 0) {
          out.decorators = node.decorators.map(d =>
            this.convertNode(d as Record<string, unknown>)!,
          );
        }
        return out;
      }

      case 'AssignmentPattern': {
        return {
          type: 'AssignmentPattern',
          left: this.convertNode(node.left as Record<string, unknown>)!,
          right: this.convertNode(node.right as Record<string, unknown>)!,
          ...sp,
        };
      }

      case 'RestElement': {
        const out: BabelNode = {
          type: 'RestElement',
          argument: this.convertNode(node.argument as Record<string, unknown>)!,
          ...sp,
        };
        if (isObject(node.typeAnnotation)) {
          out.typeAnnotation = this.convertTypeAnnotationNode(node.typeAnnotation);
        }
        if (Array.isArray(node.decorators) && node.decorators.length > 0) {
          out.decorators = node.decorators.map(d =>
            this.convertNode(d as Record<string, unknown>)!,
          );
        }
        return out;
      }

      case 'TSParameterProperty':
        return this.convertNode(node.parameter as Record<string, unknown>);

      case 'ChainExpression':
        return this.convertOptionalChain(
          node.expression as Record<string, unknown>,
        );

      case 'MemberExpression':
        return {
          type: 'MemberExpression',
          object: this.convertNode(node.object as Record<string, unknown>)!,
          property: this.convertNode(node.property as Record<string, unknown>)!,
          computed: node.computed === true,
          ...sp,
        };

      case 'CallExpression': {
        const out: BabelNode = {
          type: 'CallExpression',
          callee: this.convertNode(node.callee as Record<string, unknown>)!,
          arguments: (Array.isArray(node.arguments) ? node.arguments : []).map(a =>
            this.convertNode(a as Record<string, unknown>)!,
          ),
          ...sp,
        };
        if (isObject(node.typeArguments)) {
          out.typeArguments = this.convertTypeParameterInstantiation(node.typeArguments);
        }
        return out;
      }

      case 'NewExpression': {
        const out: BabelNode = {
          type: 'NewExpression',
          callee: this.convertNode(node.callee as Record<string, unknown>)!,
          arguments: (Array.isArray(node.arguments) ? node.arguments : []).map(a =>
            this.convertNode(a as Record<string, unknown>)!,
          ),
          ...sp,
        };
        if (isObject(node.typeArguments)) {
          out.typeArguments = this.convertTypeParameterInstantiation(node.typeArguments);
        }
        return out;
      }

      case 'ImportExpression': {
        if (node.phase != null) {
          const out: BabelNode = {
            type: 'ImportExpression',
            source: this.convertNode(node.source as Record<string, unknown>)!,
            phase: node.phase,
            ...sp,
          };
          if (isObject(node.options)) {
            out.options = this.convertNode(node.options);
          }
          return out;
        }
        const importLoc: SourceLocation = {
          source: sp.loc.source,
          start: sp.loc.start,
          end: { line: sp.loc.start.line, column: sp.loc.start.column + 6 },
        };
        const args: Array<BabelNode> = [
          this.convertNode(node.source as Record<string, unknown>)!,
        ];
        if (isObject(node.options)) {
          args.push(this.convertNode(node.options)!);
        }
        return {
          type: 'CallExpression',
          callee: {
            type: 'Import',
            start: sp.start,
            end: sp.start + 6,
            loc: importLoc,
          },
          arguments: args,
          ...sp,
        };
      }

      case 'ImportDeclaration': {
        const importKind = typeof node.importKind === 'string' ? node.importKind : 'value';
        const out: BabelNode = {
          type: 'ImportDeclaration',
          specifiers: (Array.isArray(node.specifiers) ? node.specifiers : []).map(s => {
            const spec = s as Record<string, unknown>;
            if (spec.type === 'ImportSpecifier') {
              const sSp = spanOf(spec as Partial<Span>);
              const specKind =
                importKind !== 'value'
                  ? null
                  : spec.importKind === 'type' || spec.importKind === 'typeof'
                    ? spec.importKind
                    : null;
              return {
                type: 'ImportSpecifier',
                imported: this.convertNode(spec.imported as Record<string, unknown>)!,
                local: this.convertNode(spec.local as Record<string, unknown>)!,
                importKind: specKind,
                ...sSp,
              };
            }
            return this.convertNode(spec)!;
          }),
          source: convertLiteral(node.source as Record<string, unknown>),
          importKind,
          ...sp,
        };
        if (node.phase != null) {
          out.phase = node.phase;
        }
        this.attachNonEmptyAttributes(node, out);
        return out;
      }

      case 'ImportSpecifier': {
        const specKind =
          node.importKind === 'type' || node.importKind === 'typeof'
            ? node.importKind
            : null;
        return {
          type: 'ImportSpecifier',
          imported: this.convertNode(node.imported as Record<string, unknown>)!,
          local: this.convertNode(node.local as Record<string, unknown>)!,
          importKind: specKind,
          ...sp,
        };
      }

      case 'FunctionDeclaration':
      case 'FunctionExpression':
      case 'ArrowFunctionExpression':
        return this.convertFunction(node);

      case 'FlowHookDeclaration':
        return this.convertDeclareFunction(node);

      case 'ClassDeclaration':
      case 'ClassExpression':
        return this.convertClass(node);

      case 'VariableDeclaration': {
        if (node.declare === true) {
          const decls = Array.isArray(node.declarations)
            ? (node.declarations as Array<Record<string, unknown>>)
            : [];
          const first = decls[0];
          const id = isObject(first?.id)
            ? this.convertNode(first.id)!
            : babelIdent('_', sp);
          return {
            type: 'DeclareVariable',
            id,
            ...sp,
          };
        }
        return {
          type: 'VariableDeclaration',
          kind: node.kind,
          declarations: (Array.isArray(node.declarations)
            ? (node.declarations as Array<Record<string, unknown>>)
            : []
          ).map(d => {
            const dSp = spanOf(d as Partial<Span>);
            return {
              type: 'VariableDeclarator',
              id: this.convertNode(d.id as Record<string, unknown>)!,
              init: d.init != null ? this.convertNode(d.init as Record<string, unknown>) : null,
              ...dSp,
            };
          }),
          ...sp,
        };
      }

      case 'TSEnumDeclaration':
        return this.convertEnumDeclaration(node as unknown as TSEnumDeclaration);

      case 'FlowTypeCastExpression': {
        const innerLoc: SourceLocation = {
          source: sp.loc.source,
          start: { line: sp.loc.start.line, column: sp.loc.start.column + 1 },
          end: { line: sp.loc.end.line, column: Math.max(0, sp.loc.end.column - 1) },
        };
        return {
          type: 'TypeCastExpression',
          expression: this.convertNode(node.expression as Record<string, unknown>)!,
          typeAnnotation: this.convertTypeAnnotationNode(
            node.typeAnnotation as Record<string, unknown>,
          ),
          start: sp.start,
          end: sp.end,
          loc: innerLoc,
        };
      }

      case 'TSAsExpression':
      case 'TSSatisfiesExpression':
      case 'TSTypeAssertion': {
        const ta = isObject(node.typeAnnotation) ? node.typeAnnotation : null;
        const taSp = spanOf(ta as Partial<Span>);
        return {
          type: 'TypeCastExpression',
          expression: this.convertNode(node.expression as Record<string, unknown>)!,
          typeAnnotation: babelTypeAnnotation(
            this.convertTypeNode(ta),
            taSp,
          ),
          ...sp,
        };
      }

      case 'TSNonNullExpression':
        return {
          type: 'NonNullExpression',
          expression: this.convertNode(node.expression as Record<string, unknown>)!,
          ...sp,
        };

      case 'TSTypeAliasDeclaration': {
        const isDecl = node.declare === true;
        return {
          type: isDecl ? 'DeclareTypeAlias' : 'TypeAlias',
          id: this.convertNode(node.id as Record<string, unknown>)!,
          typeParameters: isObject(node.typeParameters)
            ? this.convertTypeParameterDeclaration(node.typeParameters)
            : null,
          right: this.convertTypeNode(node.typeAnnotation as Record<string, unknown>),
          ...sp,
        };
      }

      case 'FlowOpaqueTypeDeclaration': {
        const isDecl = node.declare === true;
        const superRaw = isObject(node.legacyUpperBound)
          ? node.legacyUpperBound
          : isObject(node.upperBound)
            ? node.upperBound
            : null;
        return {
          type: isDecl ? 'DeclareOpaqueType' : 'OpaqueType',
          id: this.convertNode(node.id as Record<string, unknown>)!,
          typeParameters: isObject(node.typeParameters)
            ? this.convertTypeParameterDeclaration(node.typeParameters)
            : null,
          impltype: isObject(node.implType)
            ? this.convertTypeNode(node.implType)
            : null,
          supertype: superRaw != null ? this.convertTypeNode(superRaw) : null,
          ...sp,
        };
      }

      case 'TSInterfaceDeclaration': {
        const isDecl = node.declare === true;
        const exts = Array.isArray(node.extends)
          ? (node.extends as Array<Record<string, unknown>>).map(e =>
              this.convertHeritage(e, 'InterfaceExtends'),
            )
          : [];
        return {
          type: isDecl ? 'DeclareInterface' : 'InterfaceDeclaration',
          id: this.convertNode(node.id as Record<string, unknown>)!,
          typeParameters: isObject(node.typeParameters)
            ? this.convertTypeParameterDeclaration(node.typeParameters)
            : null,
          extends: exts,
          body: this.convertObjectTypeFromMembers(
            isObject(node.body) && Array.isArray(node.body.body)
              ? (node.body.body as Array<Record<string, unknown>>)
              : [],
            spanOf(node.body as Partial<Span>),
            false,
            false,
          ),
          ...sp,
        };
      }

      case 'FlowDeclareClass': {
        const exts = Array.isArray(node.extends)
          ? (node.extends as Array<Record<string, unknown>>).map(e =>
              this.convertHeritage(e, 'InterfaceExtends'),
            )
          : isObject(node.extends)
            ? [this.convertHeritage(node.extends, 'InterfaceExtends')]
            : [];
        const mixins = Array.isArray(node.mixins)
          ? (node.mixins as Array<Record<string, unknown>>).map(m =>
              this.convertHeritage(m, 'InterfaceExtends'),
            )
          : [];
        const impls = Array.isArray(node.implements)
          ? (node.implements as Array<Record<string, unknown>>).map(i =>
              this.convertHeritage(i, 'ClassImplements'),
            )
          : [];
        return {
          type: 'DeclareClass',
          id: this.convertNode(node.id as Record<string, unknown>)!,
          typeParameters: isObject(node.typeParameters)
            ? this.convertTypeParameterDeclaration(node.typeParameters)
            : null,
          extends: exts,
          body: this.convertObjectTypeFromMembers(
            isObject(node.body) && Array.isArray(node.body.body)
              ? (node.body.body as Array<Record<string, unknown>>)
              : [],
            spanOf(node.body as Partial<Span>),
            false,
            false,
          ),
          mixins,
          implements: impls,
          ...sp,
        };
      }

      case 'FlowDeclareFunction':
      case 'TSDeclareFunction':
        return this.convertDeclareFunction(node);

      case 'FlowDeclareModuleExports': {
        return {
          type: 'DeclareModuleExports',
          typeAnnotation: isObject(node.typeAnnotation)
            ? this.convertTypeAnnotationNode(node.typeAnnotation)
            : babelTypeAnnotation(babelAnyType(sp), sp),
          ...sp,
        };
      }

      case 'TSModuleDeclaration': {
        const bodyStmts =
          isObject(node.body) && Array.isArray(node.body.body)
            ? this.convertStatementList(node.body.body as Array<Record<string, unknown>>)
            : [];
        const bodySp = spanOf(node.body as Partial<Span>);
        return {
          type: 'DeclareModule',
          id: this.convertNode(node.id as Record<string, unknown>)!,
          body: {
            type: 'BlockStatement',
            body: bodyStmts,
            directives: [],
            ...bodySp,
          },
          kind: 'CommonJS',
          ...sp,
        };
      }

      case 'SwitchCase': {
        const rawConsequent = Array.isArray(node.consequent)
          ? (node.consequent as Array<Record<string, unknown>>)
          : [];
        return {
          type: 'SwitchCase',
          test: node.test != null ? this.convertNode(node.test as Record<string, unknown>) : null,
          consequent: this.convertStatementList(rawConsequent),
          ...sp,
        };
      }

      case 'TemplateElement': {
        const val = isObject(node.value) ? node.value : { raw: '', cooked: '' };
        return {
          type: 'TemplateElement',
          value: {
            raw: String(val.raw ?? ''),
            cooked: val.cooked === null ? null : String(val.cooked ?? ''),
          },
          tail: node.tail === true,
          ...sp,
        };
      }

      case 'TaggedTemplateExpression': {
        return {
          type: 'TaggedTemplateExpression',
          tag: this.convertNode(node.tag as Record<string, unknown>)!,
          quasi: this.convertNode(node.quasi as Record<string, unknown>)!,
          ...sp,
        };
      }

      default:
        return this.convertGenericNode(node);
    }
  }

  private convertGenericNode(node: Record<string, unknown>): BabelNode {
    const out: BabelNode = { type: String(node.type) };
    for (const key of Object.keys(node)) {
      if (key === 'range' || key === 'parent') {
        continue;
      }
      const val = node[key];
      if (val == null || typeof val !== 'object') {
        out[key] = val;
      } else if (key === 'loc') {
        out.loc = val as SourceLocation;
      } else if (Array.isArray(val)) {
        out[key] = val.map(item =>
          isObject(item) && typeof item.type === 'string'
            ? this.convertNode(item)
            : item,
        );
      } else if (typeof (val as Record<string, unknown>).type === 'string') {
        out[key] = this.convertNode(val as Record<string, unknown>);
      } else {
        out[key] = val;
      }
    }
    return out;
  }

  private convertOptionalChain(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    if (node.type === 'MemberExpression') {
      const obj = node.object as Record<string, unknown>;
      const isOptional =
        node.optional === true || this.containsDirectOptionalStep(obj);
      if (!isOptional) {
        return {
          type: 'MemberExpression',
          object: this.convertOptionalChainChild(obj),
          property: this.convertNode(node.property as Record<string, unknown>)!,
          computed: node.computed === true,
          ...sp,
        };
      }
      return {
        type: 'OptionalMemberExpression',
        object: this.convertOptionalChainChild(obj),
        property: this.convertNode(node.property as Record<string, unknown>)!,
        computed: node.computed === true,
        optional: node.optional === true,
        ...sp,
      };
    }
    if (node.type === 'CallExpression') {
      const callee = node.callee as Record<string, unknown>;
      const isOptional =
        node.optional === true || this.containsDirectOptionalStep(callee);
      const args = (Array.isArray(node.arguments) ? node.arguments : []).map(a =>
        this.convertNode(a as Record<string, unknown>)!,
      );
      if (!isOptional) {
        const out: BabelNode = {
          type: 'CallExpression',
          callee: this.convertOptionalChainChild(callee),
          arguments: args,
          ...sp,
        };
        if (isObject(node.typeArguments)) {
          out.typeArguments = this.convertTypeParameterInstantiation(node.typeArguments);
        }
        return out;
      }
      const out: BabelNode = {
        type: 'OptionalCallExpression',
        callee: this.convertOptionalChainChild(callee),
        arguments: args,
        optional: node.optional === true,
        ...sp,
      };
      if (isObject(node.typeArguments)) {
        out.typeArguments = this.convertTypeParameterInstantiation(node.typeArguments);
      }
      return out;
    }
    if (node.type === 'TSNonNullExpression') {
      return {
        type: 'NonNullExpression',
        expression: this.convertOptionalChainChild(
          node.expression as Record<string, unknown>,
        ),
        ...sp,
      };
    }
    return this.convertNode(node)!;
  }

  private convertOptionalChainChild(node: Record<string, unknown>): BabelNode {
    if (
      node.type === 'MemberExpression' ||
      node.type === 'CallExpression' ||
      node.type === 'TSNonNullExpression'
    ) {
      if (this.containsAnyOptionalStep(node)) {
        return this.convertOptionalChain(node);
      }
    }
    return this.convertNode(node)!;
  }

  // Returns true if there is an optional step reachable WITHOUT crossing a TSNonNullExpression
  // (a non-null assertion terminates an optional chain in Babel AST).
  private containsDirectOptionalStep(node: Record<string, unknown>): boolean {
    if (node.type === 'MemberExpression') {
      if (node.optional === true) {
        return true;
      }
      return isObject(node.object) && this.containsDirectOptionalStep(node.object);
    }
    if (node.type === 'CallExpression') {
      if (node.optional === true) {
        return true;
      }
      return isObject(node.callee) && this.containsDirectOptionalStep(node.callee);
    }
    return false;
  }

  private containsAnyOptionalStep(node: Record<string, unknown>): boolean {
    if (node.type === 'MemberExpression') {
      if (node.optional === true) {
        return true;
      }
      return isObject(node.object) && this.containsAnyOptionalStep(node.object);
    }
    if (node.type === 'CallExpression') {
      if (node.optional === true) {
        return true;
      }
      return isObject(node.callee) && this.containsAnyOptionalStep(node.callee);
    }
    if (node.type === 'TSNonNullExpression') {
      return isObject(node.expression) && this.containsAnyOptionalStep(node.expression);
    }
    return false;
  }

  private convertObjectExpressionProperty(prop: Record<string, unknown>): BabelNode {
    if (prop.type === 'SpreadElement') {
      return this.convertNode(prop)!;
    }
    const sp = spanOf(prop as Partial<Span>);
    const isMethod =
      prop.method === true || prop.kind === 'get' || prop.kind === 'set';

    if (isMethod && isObject(prop.value) && prop.value.type === 'FunctionExpression') {
      const fn = prop.value;
      const rawParams = Array.isArray(fn.params) ? fn.params : [];
      const out: BabelNode = {
        type: 'ObjectMethod',
        kind: prop.kind === 'init' ? 'method' : prop.kind,
        method: prop.method === true,
        computed: prop.computed === true,
        key: this.convertNode(prop.key as Record<string, unknown>)!,
        id: null,
        params: rawParams.map(p => this.convertNode(p as Record<string, unknown>)!),
        body: this.convertBlockStatement(fn.body as Record<string, unknown>),
        async: fn.async === true,
        generator: fn.generator === true,
        ...sp,
      };
      if (prop.kind === 'get' || prop.kind === 'set') {
        out.variance = null;
      }
      if (isObject(fn.typeParameters)) {
        out.typeParameters = this.convertTypeParameterDeclaration(fn.typeParameters);
      }
      if (isObject(fn.returnType)) {
        out.returnType = this.convertTypeAnnotationNode(fn.returnType);
      }
      if (Array.isArray(prop.decorators) && prop.decorators.length > 0) {
        out.decorators = prop.decorators.map(d =>
          this.convertNode(d as Record<string, unknown>)!,
        );
      }
      return out;
    }

    const out: BabelNode = {
      type: 'ObjectProperty',
      computed: prop.computed === true,
      key: this.convertNode(prop.key as Record<string, unknown>)!,
      value: this.convertNode(prop.value as Record<string, unknown>)!,
      method: false,
      shorthand: prop.shorthand === true,
      ...sp,
    };
    if (Array.isArray(prop.decorators) && prop.decorators.length > 0) {
      out.decorators = prop.decorators.map(d =>
        this.convertNode(d as Record<string, unknown>)!,
      );
    }
    return out;
  }

  private convertObjectPatternProperty(prop: Record<string, unknown>): BabelNode {
    if (prop.type === 'RestElement') {
      return this.convertNode(prop)!;
    }
    const sp = spanOf(prop as Partial<Span>);
    return {
      type: 'ObjectProperty',
      computed: prop.computed === true,
      key: this.convertNode(prop.key as Record<string, unknown>)!,
      value: this.convertNode(prop.value as Record<string, unknown>)!,
      method: false,
      shorthand: prop.shorthand === true,
      ...sp,
    };
  }

  private convertFunction(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    if (node.declare === true) {
      return this.convertDeclareFunction(node);
    }
    const rawParams = Array.isArray(node.params) ? node.params : [];
    const params = rawParams.map(p => this.convertNode(p as Record<string, unknown>)!);
    const body =
      isObject(node.body) && node.body.type === 'BlockStatement'
        ? this.convertBlockStatement(node.body)
        : this.convertNode(node.body as Record<string, unknown>)!;

    if (node.type === 'ArrowFunctionExpression') {
      const out: BabelNode = {
        type: 'ArrowFunctionExpression',
        id: null,
        params,
        body,
        async: node.async === true,
        expression: body.type !== 'BlockStatement',
        ...sp,
      };
      if (isObject(node.typeParameters)) {
        out.typeParameters = this.convertTypeParameterDeclaration(node.typeParameters);
      }
      if (isObject(node.returnType)) {
        out.returnType = this.convertTypeAnnotationNode(node.returnType);
      }
      return out;
    }

    const out: BabelNode = {
      type: String(node.type),
      id: isObject(node.id) ? this.convertNode(node.id) : null,
      params,
      body,
      generator: node.generator === true,
      async: node.async === true,
      ...sp,
    };
    if (node.type === 'FunctionDeclaration') {
      const spanKey = `${sp.start}:${sp.end}`;
      if (this.componentSpans !== null && this.componentSpans.has(spanKey)) {
        out.__componentDeclaration = true;
      } else if (this.hookSpans !== null && this.hookSpans.has(spanKey)) {
        out.__hookDeclaration = true;
      }
    }
    if (isObject(node.typeParameters)) {
      out.typeParameters = this.convertTypeParameterDeclaration(node.typeParameters);
    }
    if (isObject(node.returnType)) {
      out.returnType = this.convertTypeAnnotationNode(node.returnType);
    }
    return out;
  }

  private convertDeclareFunction(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const idSp = spanOf(node.id as Partial<Span>);
    const name = isObject(node.id) && typeof node.id.name === 'string' ? node.id.name : '_';
    const idNode = babelIdent(name, idSp);
    if (node.type === 'FlowDeclareFunction' && isObject(node.typeAnnotation)) {
      idNode.typeAnnotation = babelTypeAnnotation(
        this.convertFunctionLikeToFunctionType(node.typeAnnotation),
        spanOf(node.typeAnnotation as Partial<Span>),
      );
    } else {
      idNode.typeAnnotation = babelTypeAnnotation(
        this.convertFunctionLikeToFunctionType(node),
        sp,
      );
    }
    return {
      type: 'DeclareFunction',
      id: idNode,
      ...sp,
    };
  }

  private convertClass(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    if (node.declare === true) {
      const bodyMembers =
        isObject(node.body) && Array.isArray(node.body.body)
          ? (node.body.body as Array<Record<string, unknown>>)
          : [];
      const impls = Array.isArray(node.implements)
        ? (node.implements as Array<Record<string, unknown>>).map(impl =>
            this.convertHeritage(impl, 'ClassImplements'),
          )
        : [];
      return {
        type: 'DeclareClass',
        id: this.convertNode(node.id as Record<string, unknown>)!,
        typeParameters: isObject(node.typeParameters)
          ? this.convertTypeParameterDeclaration(node.typeParameters)
          : null,
        extends: isObject(node.superClass)
          ? [
              {
                type: 'InterfaceExtends',
                id: this.convertExpressionToTypeIdentifier(node.superClass),
                typeParameters: isObject(node.superTypeArguments)
                  ? this.convertTypeParameterInstantiation(node.superTypeArguments)
                  : null,
                ...spanOf(node.superClass as Partial<Span>),
              },
            ]
          : [],
        body: this.convertObjectTypeFromMembers(
          bodyMembers,
          spanOf(node.body as Partial<Span>),
          false,
          false,
        ),
        mixins: [],
        implements: impls,
        ...sp,
      };
    }

    const bodyNode = isObject(node.body) ? node.body : { body: [] };
    const bodySp = spanOf(bodyNode as Partial<Span>);
    const rawMembers = Array.isArray(bodyNode.body)
      ? (bodyNode.body as Array<Record<string, unknown>>)
      : [];
    const members: Array<BabelNode> = [];
    for (let i = 0; i < rawMembers.length; i++) {
      const converted = this.convertClassMember(rawMembers[i]);
      if (converted != null) {
        members.push(converted);
      }
    }

    const out: BabelNode = {
      type: String(node.type),
      id: isObject(node.id) ? this.convertNode(node.id) : null,
      superClass: isObject(node.superClass)
        ? this.convertNode(node.superClass)
        : null,
      body: {
        type: 'ClassBody',
        body: members,
        ...bodySp,
      },
      ...sp,
    };

    if (isObject(node.typeParameters)) {
      out.typeParameters = this.convertTypeParameterDeclaration(node.typeParameters);
    }
    if (isObject(node.superTypeArguments)) {
      out.superTypeParameters = this.convertTypeParameterInstantiation(
        node.superTypeArguments,
      );
    }
    if (Array.isArray(node.implements) && node.implements.length > 0) {
      out.implements = (node.implements as Array<Record<string, unknown>>).map(impl =>
        this.convertHeritage(impl, 'ClassImplements'),
      );
    }
    if (Array.isArray(node.decorators) && node.decorators.length > 0) {
      out.decorators = node.decorators.map(d =>
        this.convertNode(d as Record<string, unknown>)!,
      );
    }
    return out;
  }

  private convertClassMember(member: Record<string, unknown>): BabelNode | null {
    const sp = spanOf(member as Partial<Span>);
    switch (member.type) {
      case 'TSAbstractMethodDefinition':
      case 'TSAbstractPropertyDefinition':
      case 'TSAbstractAccessorProperty':
      case 'TSIndexSignature':
        return null;

      case 'StaticBlock': {
        const rawBody = Array.isArray(member.body)
          ? (member.body as Array<Record<string, unknown>>)
          : [];
        return {
          type: 'StaticBlock',
          body: this.convertStatementList(rawBody),
          ...sp,
        };
      }

      case 'MethodDefinition': {
        const fn = member.value as Record<string, unknown>;
        const isPrivate =
          isObject(member.key) && member.key.type === 'PrivateIdentifier';
        const rawParams = Array.isArray(fn.params) ? fn.params : [];
        const out: BabelNode = {
          type: isPrivate ? 'ClassPrivateMethod' : 'ClassMethod',
          kind: member.kind,
          static: member.static === true,
          key: this.convertNode(member.key as Record<string, unknown>)!,
          id: null,
          params: rawParams.map(p => this.convertNode(p as Record<string, unknown>)!),
          body: this.convertBlockStatement(fn.body as Record<string, unknown>),
          async: fn.async === true,
          generator: fn.generator === true,
          ...sp,
        };
        if (!isPrivate) {
          out.computed = member.computed === true;
        }
        if (isObject(fn.typeParameters)) {
          out.typeParameters = this.convertTypeParameterDeclaration(fn.typeParameters);
        }
        if (isObject(fn.returnType)) {
          out.returnType = this.convertTypeAnnotationNode(fn.returnType);
        }
        return out;
      }

      case 'AccessorProperty': {
        const out: BabelNode = {
          type: 'ClassAccessorProperty',
          key: this.convertNode(member.key as Record<string, unknown>)!,
          value: isObject(member.value) ? this.convertNode(member.value) : null,
          computed: member.computed === true,
          static: member.static === true,
          ...sp,
        };
        if (isObject(member.typeAnnotation)) {
          out.typeAnnotation = this.convertTypeAnnotationNode(member.typeAnnotation);
        }
        return out;
      }

      case 'PropertyDefinition': {
        const isPrivate =
          isObject(member.key) && member.key.type === 'PrivateIdentifier';
        const out: BabelNode = {
          type: isPrivate ? 'ClassPrivateProperty' : 'ClassProperty',
          key: this.convertNode(member.key as Record<string, unknown>)!,
          value: isObject(member.value)
            ? this.convertNode(member.value)
            : null,
          static: member.static === true,
          variance: null,
          ...sp,
        };
        if (!isPrivate) {
          out.computed = member.computed === true;
          if (member.declare === true) {
            out.declare = true;
          }
          if (member.optional === true) {
            out.optional = true;
          }
        }
        if (isObject(member.typeAnnotation)) {
          out.typeAnnotation = this.convertTypeAnnotationNode(member.typeAnnotation);
        }
        return out;
      }

      default:
        return this.convertNode(member);
    }
  }

  private convertEnumDeclaration(node: TSEnumDeclaration): BabelNode {
    const sp = spanOf(node);
    const id = this.convertNode(node.id as unknown as Record<string, unknown>)!;
    if (node.declare === true) {
      return babelDeclareVariable(id, sp);
    }
    const bodySp = spanOf(node.body);
    const members = node.body.members;
    const explicitType = node.body.explicitType ?? null;
    const hasUnknownMembers = node.body.hasUnknownMembers === true;

    let bodyKind: 'string' | 'number' | 'boolean' | 'symbol' | 'bigInt' =
      explicitType ?? 'string';
    if (explicitType == null) {
      for (let i = 0; i < members.length; i++) {
        const init = members[i].initializer;
        if (init == null) {
          continue;
        }
        const kind = this.inferEnumInitKind(init as unknown as Record<string, unknown>);
        if (kind != null) {
          bodyKind = kind;
          break;
        }
      }
    }

    const babelMembers = members.map(m => this.convertEnumMember(m, bodyKind));
    let babelBody: BabelNode;
    switch (bodyKind) {
      case 'symbol':
        babelBody = {
          type: 'EnumSymbolBody',
          members: babelMembers,
          hasUnknownMembers,
          ...bodySp,
        };
        break;
      case 'number':
        babelBody = {
          type: 'EnumNumberBody',
          members: babelMembers,
          explicitType: explicitType != null,
          hasUnknownMembers,
          ...bodySp,
        };
        break;
      case 'boolean':
        babelBody = {
          type: 'EnumBooleanBody',
          members: babelMembers,
          explicitType: explicitType != null,
          hasUnknownMembers,
          ...bodySp,
        };
        break;
      case 'bigInt':
        babelBody = {
          type: 'EnumBigIntBody',
          members: babelMembers,
          explicitType: explicitType != null,
          hasUnknownMembers,
          ...bodySp,
        };
        break;
      default:
        babelBody = {
          type: 'EnumStringBody',
          members: babelMembers,
          explicitType: explicitType != null,
          hasUnknownMembers,
          ...bodySp,
        };
        break;
    }

    return {
      type: 'EnumDeclaration',
      id,
      body: babelBody,
      ...sp,
    };
  }

  private inferEnumInitKind(
    init: Record<string, unknown>,
  ): 'string' | 'number' | 'boolean' | 'bigInt' | null {
    if (init.type === 'Literal') {
      if (typeof init.bigint === 'string') return 'bigInt';
      if (typeof init.value === 'string') return 'string';
      if (typeof init.value === 'number') return 'number';
      if (typeof init.value === 'boolean') return 'boolean';
    }
    if (init.type === 'UnaryExpression' && isObject(init.argument)) {
      return this.inferEnumInitKind(init.argument);
    }
    return null;
  }

  private convertEnumMemberInit(rawInit: Record<string, unknown>): BabelNode {
    const initSp = spanOf(rawInit as Partial<Span>);
    if (
      rawInit.type === 'UnaryExpression' &&
      (rawInit.operator === '-' || rawInit.operator === '+') &&
      isObject(rawInit.argument) &&
      rawInit.argument.type === 'Literal'
    ) {
      const arg = rawInit.argument;
      const op = rawInit.operator;
      if (typeof arg.value === 'number') {
        const val = op === '-' ? -arg.value : arg.value;
        const raw = `${op}${typeof arg.raw === 'string' ? arg.raw : String(arg.value)}`;
        return {
          type: 'NumericLiteral',
          value: val,
          extra: { rawValue: val, raw },
          ...initSp,
        };
      }
      if (typeof arg.bigint === 'string') {
        const val = op === '-' ? `-${arg.bigint}` : arg.bigint;
        const raw = `${op}${typeof arg.raw === 'string' ? arg.raw : `${arg.bigint}n`}`;
        return {
          type: 'BigIntLiteral',
          value: val,
          extra: { rawValue: val, raw },
          ...initSp,
        };
      }
    }
    return this.convertNode(rawInit)!;
  }

  private convertEnumMember(
    member: TSEnumMember,
    bodyKind: 'string' | 'number' | 'boolean' | 'symbol' | 'bigInt',
  ): BabelNode {
    const sp = spanOf(member);
    const id = this.convertNode(member.id as unknown as Record<string, unknown>)!;
    if (member.initializer == null) {
      return {
        type: 'EnumDefaultedMember',
        id,
        ...sp,
      };
    }
    const rawInit = member.initializer as unknown as Record<string, unknown>;
    const init = this.convertEnumMemberInit(rawInit);
    const initKind = this.inferEnumInitKind(rawInit) ?? bodyKind;
    const memberType =
      initKind === 'number'
        ? 'EnumNumberMember'
        : initKind === 'boolean'
          ? 'EnumBooleanMember'
          : initKind === 'bigInt'
            ? 'EnumBigIntMember'
            : 'EnumStringMember';
    return {
      type: memberType,
      id,
      init,
      ...sp,
    };
  }

  private convertTypeAnnotationNode(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const inner = isObject(node.typeAnnotation)
      ? this.convertTypeNode(node.typeAnnotation)
      : babelAnyType(sp);
    return babelTypeAnnotation(inner, sp);
  }

  private convertTypeParameterDeclaration(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const rawParams = Array.isArray(node.params)
      ? (node.params as Array<Record<string, unknown>>)
      : [];
    return {
      type: 'TypeParameterDeclaration',
      params: rawParams.map(p => this.convertTypeParameter(p)),
      ...sp,
    };
  }

  private convertTypeParameter(p: Record<string, unknown>): BabelNode {
    const sp = spanOf(p as Partial<Span>);
    const name =
      typeof p.name === 'string'
        ? p.name
        : isObject(p.name) && typeof p.name.name === 'string'
          ? p.name.name
          : '_';
    const bound = isObject(p.constraint)
      ? babelTypeAnnotation(
          this.convertTypeNode(p.constraint),
          spanOf(p.constraint as Partial<Span>),
        )
      : null;
    const def = isObject(p.default) ? this.convertTypeNode(p.default) : null;
    const variance =
      p.out === true
        ? { type: 'Variance', kind: 'plus', ...sp }
        : p.in === true
          ? { type: 'Variance', kind: 'minus', ...sp }
          : null;
    return {
      type: 'TypeParameter',
      name,
      const: p.const === true,
      bound,
      variance,
      default: def,
      usesExtendsBound: false,
      ...sp,
    };
  }

  private convertTypeParameterInstantiation(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const rawParams = Array.isArray(node.params)
      ? (node.params as Array<Record<string, unknown>>)
      : [];
    return {
      type: 'TypeParameterInstantiation',
      params: rawParams.map(p => this.convertTypeNode(p)),
      ...sp,
    };
  }

  private convertHeritage(
    node: Record<string, unknown>,
    babelType: 'InterfaceExtends' | 'ClassImplements',
  ): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const id = isObject(node.expression)
      ? this.convertExpressionToTypeIdentifier(node.expression)
      : babelIdent('_', sp);
    const typeParameters = isObject(node.typeArguments)
      ? this.convertTypeParameterInstantiation(node.typeArguments)
      : null;
    return {
      type: babelType,
      id,
      typeParameters,
      ...sp,
    };
  }

  private convertExpressionToTypeIdentifier(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    if (node.type === 'TSQualifiedName') {
      return {
        type: 'QualifiedTypeIdentifier',
        qualification: this.convertExpressionToTypeIdentifier(
          node.left as Record<string, unknown>,
        ),
        id: this.convertNode(node.right as Record<string, unknown>)!,
        ...sp,
      };
    }
    if (node.type === 'MemberExpression' && node.computed !== true) {
      return {
        type: 'QualifiedTypeIdentifier',
        qualification: this.convertExpressionToTypeIdentifier(
          node.object as Record<string, unknown>,
        ),
        id: this.convertNode(node.property as Record<string, unknown>)!,
        ...sp,
      };
    }
    if (node.type === 'Identifier') {
      return babelIdent(String(node.name ?? ''), sp);
    }
    return babelIdent('_', sp);
  }

  private convertTypeNode(node: Record<string, unknown> | null | undefined): BabelNode {
    if (node == null || !isObject(node)) {
      return babelAnyType(spanOf(null));
    }
    const sp = spanOf(node as Partial<Span>);

    switch (node.type) {
      case 'TSAnyKeyword':
        return { type: 'AnyTypeAnnotation', ...sp };
      case 'TSUnknownKeyword':
      case 'FlowMixedKeyword':
        return { type: 'MixedTypeAnnotation', ...sp };
      case 'TSNeverKeyword':
      case 'FlowEmptyKeyword':
        return { type: 'EmptyTypeAnnotation', ...sp };
      case 'FlowExistsType':
        return { type: 'ExistsTypeAnnotation', ...sp };
      case 'TSVoidKeyword':
      case 'TSUndefinedKeyword':
        return { type: 'VoidTypeAnnotation', ...sp };
      case 'TSNullKeyword':
        return { type: 'NullLiteralTypeAnnotation', ...sp };
      case 'TSBooleanKeyword':
        return { type: 'BooleanTypeAnnotation', ...sp };
      case 'TSNumberKeyword':
        return { type: 'NumberTypeAnnotation', ...sp };
      case 'TSStringKeyword':
        return { type: 'StringTypeAnnotation', ...sp };
      case 'TSSymbolKeyword':
        return babelSimpleGeneric('symbol', sp);
      case 'TSBigIntKeyword':
        return babelSimpleGeneric('bigint', sp);
      case 'TSObjectKeyword':
        return babelSimpleGeneric('Object', sp);
      case 'TSThisType':
        return { type: 'ThisTypeAnnotation', ...sp };

      case 'TSParenthesizedType':
        return this.convertTypeNode(node.typeAnnotation as Record<string, unknown>);

      case 'FlowNullableType':
        return {
          type: 'NullableTypeAnnotation',
          typeAnnotation: this.convertTypeNode(
            node.typeAnnotation as Record<string, unknown>,
          ),
          ...sp,
        };

      case 'TSUnionType':
        return {
          type: 'UnionTypeAnnotation',
          types: (Array.isArray(node.types) ? node.types : []).map(t =>
            this.convertTypeNode(t as Record<string, unknown>),
          ),
          ...sp,
        };

      case 'TSIntersectionType':
        return {
          type: 'IntersectionTypeAnnotation',
          types: (Array.isArray(node.types) ? node.types : []).map(t =>
            this.convertTypeNode(t as Record<string, unknown>),
          ),
          ...sp,
        };

      case 'TSArrayType':
        return {
          type: 'ArrayTypeAnnotation',
          elementType: this.convertTypeNode(node.elementType as Record<string, unknown>),
          ...sp,
        };

      case 'TSTupleType': {
        const elems = Array.isArray(node.elementTypes)
          ? (node.elementTypes as Array<Record<string, unknown>>)
          : [];
        return {
          type: 'TupleTypeAnnotation',
          types: elems.map(el => {
            if (el.type === 'TSNamedTupleMember' || el.type === 'TSRestType') {
              return babelAnyType(spanOf(el as Partial<Span>));
            }
            if (el.type === 'TSOptionalType') {
              return this.convertTypeNode(el.typeAnnotation as Record<string, unknown>);
            }
            return this.convertTypeNode(el);
          }),
          ...sp,
        };
      }

      case 'TSLiteralType':
        return this.convertLiteralType(node);

      case 'TSTypeReference': {
        if (
          isObject(node.typeName) &&
          node.typeName.type === 'Identifier' &&
          !isObject(node.typeArguments)
        ) {
          if (node.typeName.name === 'mixed') {
            return { type: 'MixedTypeAnnotation', ...sp };
          }
          if (node.typeName.name === 'empty') {
            return { type: 'EmptyTypeAnnotation', ...sp };
          }
        }
        const id = isObject(node.typeName)
          ? this.convertExpressionToTypeIdentifier(node.typeName)
          : babelIdent('_', sp);
        const typeParameters = isObject(node.typeArguments)
          ? this.convertTypeParameterInstantiation(node.typeArguments)
          : null;
        return {
          type: 'GenericTypeAnnotation',
          id,
          typeParameters,
          ...sp,
        };
      }

      case 'TSTypeQuery': {
        const exprName = isObject(node.exprName)
          ? this.convertExpressionToTypeIdentifier(node.exprName)
          : babelIdent('_', sp);
        const argSp = spanOf(node.exprName as Partial<Span>);
        return {
          type: 'TypeofTypeAnnotation',
          argument: {
            type: 'GenericTypeAnnotation',
            id: exprName,
            typeParameters: null,
            ...argSp,
          },
          ...sp,
        };
      }

      case 'TSTypeLiteral':
      case 'FlowObjectType': {
        const members = Array.isArray(node.members)
          ? (node.members as Array<Record<string, unknown>>)
          : [];
        return this.convertObjectTypeFromMembers(
          members,
          sp,
          node.exact === true,
          node.inexact === true,
        );
      }

      case 'FlowInterfaceType': {
        const exts = Array.isArray(node.extends)
          ? (node.extends as Array<Record<string, unknown>>).map(e =>
              this.convertHeritage(e, 'InterfaceExtends'),
            )
          : [];
        const bodyMembers =
          isObject(node.body) && Array.isArray(node.body.body)
            ? (node.body.body as Array<Record<string, unknown>>)
            : [];
        return {
          type: 'InterfaceTypeAnnotation',
          extends: exts,
          body: this.convertObjectTypeFromMembers(
            bodyMembers,
            spanOf(node.body as Partial<Span>),
            false,
            false,
          ),
          ...sp,
        };
      }

      case 'TSFunctionType':
      case 'FlowFunctionType': {
        if (node.hook === true) {
          return babelAnyType(sp);
        }
        return this.convertFunctionLikeToFunctionType(node);
      }

      // Downgrade Flow/TS constructs not supported by Babel 7 Flow strip-types to `any`
      // (matches `crates/flow_parser/src/babel_adapter/strip_flow.rs`).
      default:
        return babelAnyType(sp);
    }
  }

  private convertLiteralType(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const lit = isObject(node.literal) ? node.literal : null;
    if (lit == null) {
      return babelAnyType(sp);
    }
    if (lit.type === 'UnaryExpression' && isObject(lit.argument) && lit.argument.type === 'Literal') {
      const arg = lit.argument;
      const op = lit.operator === '-' ? '-' : '+';
      if (typeof arg.bigint === 'string') {
        const val = `${op}${arg.bigint}`;
        return {
          type: 'BigIntLiteralTypeAnnotation',
          value: null,
          raw: `${val}n`,
          extra: { rawValue: val, raw: `${val}n` },
          ...sp,
        };
      }
      if (typeof arg.value === 'number') {
        const val = op === '-' ? -arg.value : arg.value;
        const raw = `${op}${typeof arg.raw === 'string' ? arg.raw : String(arg.value)}`;
        return {
          type: 'NumberLiteralTypeAnnotation',
          value: val,
          extra: { rawValue: val, raw },
          ...sp,
        };
      }
    }
    if (lit.type === 'Literal') {
      const raw = typeof lit.raw === 'string' ? lit.raw : undefined;
      if (typeof lit.bigint === 'string') {
        return {
          type: 'BigIntLiteralTypeAnnotation',
          value: null,
          raw: raw ?? `${lit.bigint}n`,
          extra: { rawValue: lit.bigint, raw: raw ?? `${lit.bigint}n` },
          ...sp,
        };
      }
      if (typeof lit.value === 'string') {
        return {
          type: 'StringLiteralTypeAnnotation',
          value: lit.value,
          extra: { rawValue: lit.value, raw: raw ?? JSON.stringify(lit.value) },
          ...sp,
        };
      }
      if (typeof lit.value === 'number') {
        return {
          type: 'NumberLiteralTypeAnnotation',
          value: lit.value,
          extra: { rawValue: lit.value, raw: raw ?? String(lit.value) },
          ...sp,
        };
      }
      if (typeof lit.value === 'boolean') {
        return {
          type: 'BooleanLiteralTypeAnnotation',
          value: lit.value,
          ...sp,
        };
      }
      if (lit.value === null) {
        return { type: 'NullLiteralTypeAnnotation', ...sp };
      }
    }
    return babelAnyType(sp);
  }

  private convertFunctionLikeToFunctionType(node: Record<string, unknown>): BabelNode {
    const sp = spanOf(node as Partial<Span>);
    const rawParams = Array.isArray(node.params)
      ? (node.params as Array<Record<string, unknown>>)
      : [];
    const params: Array<BabelNode> = [];
    let rest: BabelNode | null = null;
    for (let i = 0; i < rawParams.length; i++) {
      const p = rawParams[i];
      const pSp = spanOf(p as Partial<Span>);
      if (p.type === 'Identifier' && p.name === 'this' && i === 0) {
        continue;
      }
      if (p.type === 'FlowFunctionTypeParameter') {
        const paramName =
          isObject(p.name) && p.name.type === 'Identifier'
            ? babelIdent(String(p.name.name ?? ''), spanOf(p.name as Partial<Span>))
            : null;
        const typeAnnotation = isObject(p.typeAnnotation)
          ? this.convertTypeNode(p.typeAnnotation)
          : babelAnyType(pSp);
        params.push({
          type: 'FunctionTypeParam',
          name: paramName,
          typeAnnotation,
          optional: p.optional === true,
          ...pSp,
        });
      } else if (p.type === 'RestElement') {
        const argName =
          isObject(p.argument) && p.argument.type === 'Identifier'
            ? babelIdent(String(p.argument.name ?? ''), spanOf(p.argument as Partial<Span>))
            : null;
        const typeAnnotation = isObject(p.typeAnnotation)
          ? this.convertTypeNode(p.typeAnnotation.typeAnnotation as Record<string, unknown>)
          : babelAnyType(pSp);
        rest = {
          type: 'FunctionTypeParam',
          name: argName,
          typeAnnotation,
          optional: false,
          ...pSp,
        };
      } else if (
        p.type === 'Identifier' &&
        !isObject(p.typeAnnotation) &&
        node.type === 'TSFunctionType'
      ) {
        params.push({
          type: 'FunctionTypeParam',
          name: null,
          typeAnnotation: babelSimpleGeneric(String(p.name ?? '_'), pSp),
          optional: p.optional === true,
          ...pSp,
        });
      } else {
        const paramName =
          p.type === 'Identifier' ? babelIdent(String(p.name ?? ''), pSp) : null;
        const typeAnnotation = isObject(p.typeAnnotation)
          ? this.convertTypeNode(p.typeAnnotation.typeAnnotation as Record<string, unknown>)
          : babelAnyType(pSp);
        params.push({
          type: 'FunctionTypeParam',
          name: paramName,
          typeAnnotation,
          optional: p.optional === true,
          ...pSp,
        });
      }
    }
    if (rest == null && isObject(node.rest)) {
      const r = node.rest;
      const rSp = spanOf(r as Partial<Span>);
      const argName =
        isObject(r.name) && r.name.type === 'Identifier'
          ? babelIdent(String(r.name.name ?? ''), spanOf(r.name as Partial<Span>))
          : null;
      const typeAnnotation = isObject(r.typeAnnotation)
        ? this.convertTypeNode(r.typeAnnotation)
        : babelAnyType(rSp);
      rest = {
        type: 'FunctionTypeParam',
        name: argName,
        typeAnnotation,
        optional: false,
        ...rSp,
      };
    }
    const retNode = isObject(node.returnType)
      ? this.convertTypeNode(
          (node.returnType.type === 'TSTypeAnnotation'
            ? node.returnType.typeAnnotation
            : node.returnType) as Record<string, unknown>,
        )
      : babelAnyType(sp);
    return {
      type: 'FunctionTypeAnnotation',
      params,
      rest,
      returnType: retNode,
      typeParameters: isObject(node.typeParameters)
        ? this.convertTypeParameterDeclaration(node.typeParameters)
        : null,
      ...sp,
    };
  }

  private convertObjectTypeFromMembers(
    members: Array<Record<string, unknown>>,
    sp: BabelSpan,
    exact: boolean,
    inexact: boolean,
  ): BabelNode {
    const properties: Array<BabelNode> = [];
    const indexers: Array<BabelNode> = [];
    const callProperties: Array<BabelNode> = [];
    const internalSlots: Array<BabelNode> = [];

    for (let i = 0; i < members.length; i++) {
      const m = members[i];
      const mSp = spanOf(m as Partial<Span>);
      switch (m.type) {
        case 'PropertyDefinition':
        case 'TSPropertySignature': {
          const key = isObject(m.key)
            ? m.key.type === 'Literal'
              ? convertLiteral(m.key)
              : babelIdent(String(m.key.name ?? '_'), spanOf(m.key as Partial<Span>))
            : babelIdent('_', mSp);
          const value =
            isObject(m.typeAnnotation) && isObject(m.typeAnnotation.typeAnnotation)
              ? this.convertTypeNode(m.typeAnnotation.typeAnnotation)
              : babelAnyType(mSp);
          properties.push({
            type: 'ObjectTypeProperty',
            key,
            value,
            method: false,
            optional: m.optional === true,
            static: m.static === true,
            proto: false,
            variance: m.readonly === true ? { type: 'Variance', kind: 'plus', ...mSp } : null,
            kind: 'init',
            ...mSp,
          });
          break;
        }
        case 'MethodDefinition': {
          const key = isObject(m.key)
            ? m.key.type === 'Literal'
              ? convertLiteral(m.key)
              : babelIdent(String(m.key.name ?? '_'), spanOf(m.key as Partial<Span>))
            : babelIdent('_', mSp);
          const fnNode = isObject(m.value) ? m.value : m;
          properties.push({
            type: 'ObjectTypeProperty',
            key,
            value: this.convertFunctionLikeToFunctionType(fnNode),
            method: true,
            optional: m.optional === true,
            static: m.static === true,
            proto: false,
            variance: null,
            kind: m.kind === 'get' || m.kind === 'set' ? m.kind : 'init',
            ...mSp,
          });
          break;
        }
        case 'TSMethodSignature': {
          const key = isObject(m.key)
            ? m.key.type === 'Literal'
              ? convertLiteral(m.key)
              : babelIdent(String(m.key.name ?? '_'), spanOf(m.key as Partial<Span>))
            : babelIdent('_', mSp);
          properties.push({
            type: 'ObjectTypeProperty',
            key,
            value: this.convertFunctionLikeToFunctionType(m),
            method: true,
            optional: m.optional === true,
            static: false,
            proto: false,
            variance: null,
            kind: m.kind === 'get' || m.kind === 'set' ? m.kind : 'init',
            ...mSp,
          });
          break;
        }
        case 'TSIndexSignature': {
          const params = Array.isArray(m.parameters)
            ? (m.parameters as Array<Record<string, unknown>>)
            : [];
          const first = params[0];
          const id =
            isObject(first) && first.type === 'Identifier'
              ? babelIdent(String(first.name ?? ''), spanOf(first as Partial<Span>))
              : null;
          const keyType =
            isObject(first) &&
            isObject(first.typeAnnotation) &&
            isObject(first.typeAnnotation.typeAnnotation)
              ? this.convertTypeNode(first.typeAnnotation.typeAnnotation)
              : babelAnyType(mSp);
          const valType =
            isObject(m.typeAnnotation) && isObject(m.typeAnnotation.typeAnnotation)
              ? this.convertTypeNode(m.typeAnnotation.typeAnnotation)
              : babelAnyType(mSp);
          indexers.push({
            type: 'ObjectTypeIndexer',
            id,
            key: keyType,
            value: valType,
            static: m.static === true,
            variance: m.readonly === true ? { type: 'Variance', kind: 'plus', ...mSp } : null,
            ...mSp,
          });
          break;
        }
        case 'TSCallSignatureDeclaration': {
          callProperties.push({
            type: 'ObjectTypeCallProperty',
            value: this.convertFunctionLikeToFunctionType(m),
            static: false,
            ...mSp,
          });
          break;
        }
        case 'FlowObjectTypeProperty': {
          const key = isObject(m.key)
            ? m.key.type === 'Literal'
              ? convertLiteral(m.key)
              : babelIdent(String(m.key.name ?? '_'), spanOf(m.key as Partial<Span>))
            : babelIdent('_', mSp);
          const value = isObject(m.value)
            ? this.convertTypeNode(m.value)
            : babelAnyType(mSp);
          const variance =
            m.readonly === true
              ? { type: 'Variance', kind: 'plus', ...mSp }
              : m.writeonly === true
                ? { type: 'Variance', kind: 'minus', ...mSp }
                : null;
          properties.push({
            type: 'ObjectTypeProperty',
            key,
            value,
            method: m.method === true,
            optional: m.optional === true,
            static: m.static === true,
            proto: m.proto === true,
            variance,
            kind: m.kind === 'get' || m.kind === 'set' ? m.kind : 'init',
            ...mSp,
          });
          break;
        }
        case 'FlowObjectTypeIndexer': {
          const id =
            isObject(m.id) && m.id.type === 'Identifier'
              ? babelIdent(String(m.id.name ?? ''), spanOf(m.id as Partial<Span>))
              : null;
          const keyType = isObject(m.key) ? this.convertTypeNode(m.key) : babelAnyType(mSp);
          const valType = isObject(m.value) ? this.convertTypeNode(m.value) : babelAnyType(mSp);
          const variance =
            m.readonly === true
              ? { type: 'Variance', kind: 'plus', ...mSp }
              : m.writeonly === true
                ? { type: 'Variance', kind: 'minus', ...mSp }
                : null;
          indexers.push({
            type: 'ObjectTypeIndexer',
            id,
            key: keyType,
            value: valType,
            static: m.static === true,
            variance,
            ...mSp,
          });
          break;
        }
        case 'FlowObjectTypeCallProperty': {
          callProperties.push({
            type: 'ObjectTypeCallProperty',
            value: isObject(m.value)
              ? this.convertFunctionLikeToFunctionType(m.value)
              : babelAnyType(mSp),
            static: m.static === true,
            ...mSp,
          });
          break;
        }
        case 'FlowObjectTypeInternalSlot': {
          internalSlots.push({
            type: 'ObjectTypeInternalSlot',
            id: isObject(m.id)
              ? babelIdent(String(m.id.name ?? '_'), spanOf(m.id as Partial<Span>))
              : babelIdent('_', mSp),
            value: isObject(m.value) ? this.convertTypeNode(m.value) : babelAnyType(mSp),
            optional: m.optional === true,
            static: m.static === true,
            method: m.method === true,
            ...mSp,
          });
          break;
        }
        case 'FlowObjectTypeSpreadProperty': {
          properties.push({
            type: 'ObjectTypeSpreadProperty',
            argument: this.convertTypeNode(m.argument as Record<string, unknown>),
            ...mSp,
          });
          break;
        }
        default:
          break;
      }
    }

    return {
      type: 'ObjectTypeAnnotation',
      properties,
      indexers,
      callProperties,
      internalSlots,
      exact,
      inexact,
      ...sp,
    };
  }
}

export function buildBabelFile(
  program: Program,
  comments: ReadonlyArray<Comment>,
  _tokens: Array<Token> | null,
  formattedErrors: Array<ParserError>,
  sourceText: string,
  locator: LineLocator,
  options: NormalizedParserOptions,
  componentSpans: Set<string> | null,
  hookSpans: Set<string> | null,
): BabelFile {
  const converter = new BabelConverter(
    sourceText,
    locator,
    options,
    componentSpans,
    hookSpans,
  );
  const babelProgram = converter.convertProgram(program);

  const babelComments: Array<BabelComment> = comments.map(c => ({
    type: c.type === 'Block' ? 'CommentBlock' : 'CommentLine',
    value: c.value,
    loc: c.loc,
    start: c.start,
    end: c.end,
  }));

  const file: BabelFile = {
    type: 'File',
    program: babelProgram,
    comments: babelComments,
    ...(options.throwOnParseErrors === false ? { errors: formattedErrors } : {}),
    loc: babelProgram.loc,
    start: babelProgram.start,
    end: babelProgram.end,
  };
  return file;
}
