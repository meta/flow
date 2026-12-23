/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

import type {
  ArrowFunctionExpression,
  BinaryExpression,
  BindingIdentifier,
  BlockStatement,
  CallExpression,
  ESNode,
  Expression,
  FlowMatchExpression,
  FlowMatchExpressionCase,
  FlowMatchObjectPattern,
  FlowMatchPattern,
  FlowMatchStatement,
  FlowMatchStatementCase,
  FunctionDeclaration,
  IdentifierName,
  IdentifierReference,
  LabeledStatement,
  LogicalExpression,
  ObjectPattern,
  Program,
  Range,
  SourceLocation,
  Span,
  Statement,
  StaticMemberExpression,
  StringLiteral,
  VariableDeclaration,
  VariableDeclarationKind,
} from '../generated/ast';
import { SimpleTransform, astNodeMutationHelpers } from './transform';
import { SimpleTraverser } from './traverse';

const ZERO_LOC: SourceLocation = {
  source: null,
  start: { line: 1, column: 0 },
  end: { line: 1, column: 0 },
};

function spanOf(base?: Partial<Span> | null): Span {
  const loc = base?.loc ?? ZERO_LOC;
  const range: Range = base?.range ?? [0, 0];
  return {
    start: base?.start ?? range[0],
    end: base?.end ?? range[1],
    range,
    loc,
  };
}

function cloneNode<T extends ESNode>(node: T): T {
  return astNodeMutationHelpers.deepCloneNode(node);
}

function identRef(name: string, base: Span): IdentifierReference {
  return { type: 'Identifier', name, ...spanOf(base) };
}

function identName(name: string, base: Span): IdentifierName {
  return { type: 'Identifier', name, ...spanOf(base) };
}

function bindingIdent(name: string, base: Span): BindingIdentifier {
  return { type: 'Identifier', name, ...spanOf(base) };
}

function strLit(value: string, base: Span): StringLiteral {
  return {
    type: 'Literal',
    value,
    raw: JSON.stringify(value),
    ...spanOf(base),
  };
}

function callExpr(callee: Expression, args: Array<Expression>, base: Span): CallExpression {
  return {
    type: 'CallExpression',
    callee,
    arguments: args,
    optional: false,
    typeArguments: null,
    ...spanOf(base),
  };
}

function memberExpr(
  object: Expression,
  property: IdentifierName,
  base: Span,
): StaticMemberExpression {
  return {
    type: 'MemberExpression',
    object,
    property,
    computed: false,
    optional: false,
    ...spanOf(base),
  };
}

type MatchKey =
  | { readonly kind: 'identifier'; readonly name: string; readonly span: Span }
  | { readonly kind: 'expr'; readonly expr: Expression; readonly name: string };

type Condition =
  | { readonly kind: 'eq'; readonly key: ReadonlyArray<MatchKey>; readonly arg: Expression }
  | { readonly kind: 'isNan'; readonly key: ReadonlyArray<MatchKey> }
  | {
      readonly kind: 'array';
      readonly key: ReadonlyArray<MatchKey>;
      readonly length: number;
      readonly atLeast: boolean;
    }
  | { readonly kind: 'object'; readonly key: ReadonlyArray<MatchKey> }
  | {
      readonly kind: 'instanceof';
      readonly key: ReadonlyArray<MatchKey>;
      readonly constructor: Expression;
    }
  | { readonly kind: 'propExists'; readonly key: ReadonlyArray<MatchKey>; readonly name: string }
  | { readonly kind: 'or'; readonly alternatives: ReadonlyArray<ReadonlyArray<Condition>> };

type MatchBinding =
  | {
      readonly kind: 'id';
      readonly key: ReadonlyArray<MatchKey>;
      readonly varKind: VariableDeclarationKind;
      readonly id: BindingIdentifier;
    }
  | {
      readonly kind: 'arrayRest';
      readonly key: ReadonlyArray<MatchKey>;
      readonly varKind: VariableDeclarationKind;
      readonly id: BindingIdentifier;
      readonly exclude: number;
    }
  | {
      readonly kind: 'objectRest';
      readonly key: ReadonlyArray<MatchKey>;
      readonly varKind: VariableDeclarationKind;
      readonly id: BindingIdentifier;
      readonly exclude: ReadonlyArray<MatchKey>;
    };

interface CaseAnalysis<B> {
  readonly conditions: ReadonlyArray<Condition>;
  readonly bindings: ReadonlyArray<MatchBinding>;
  readonly guard: Expression | null;
  readonly body: B;
}

class GenId {
  private next = 0;
  private readonly prefix: string;
  private readonly used = new Set<string>();

  constructor(transformPrefix: string) {
    this.prefix = `$$gen$${transformPrefix}`;
  }

  addUsage(name: string): void {
    if (name.startsWith(this.prefix)) {
      this.used.add(name);
    }
  }

  id(): string {
    while (true) {
      const name = `${this.prefix}${this.next}`;
      this.next += 1;
      if (!this.used.has(name)) {
        this.used.add(name);
        return name;
      }
    }
  }
}

function isSimpleArgument(expr: Expression): boolean {
  if (expr.type === 'Identifier' || (expr as unknown as { type: string }).type === 'Super') {
    return true;
  }
  if (expr.type === 'MemberExpression') {
    if (expr.computed === false) {
      return isSimpleArgument(expr.object);
    }
    const prop = expr.property;
    if (
      prop.type === 'Literal' &&
      (typeof prop.value === 'string' ||
        typeof prop.value === 'number' ||
        typeof (prop as unknown as { bigint?: unknown }).bigint === 'string')
    ) {
      return isSimpleArgument(expr.object);
    }
  }
  return false;
}

function needsPropExists(pattern: FlowMatchPattern): boolean {
  switch (pattern.type) {
    case 'FlowMatchWildcardPattern':
    case 'FlowMatchBindingPattern':
    case 'Identifier':
    case 'MemberExpression':
      return true;
    case 'FlowMatchAsPattern':
      return needsPropExists(pattern.pattern);
    case 'FlowMatchOrPattern':
      return pattern.patterns.some(needsPropExists);
    default:
      return false;
  }
}

function keyFromPropKey(key: FlowMatchObjectPattern['properties'][number]['key']): MatchKey {
  if (key.type === 'Identifier') {
    return { kind: 'identifier', name: key.name, span: spanOf(key) };
  }
  const lit = key as unknown as { value?: unknown; bigint?: string; raw?: string };
  const name =
    typeof lit.bigint === 'string'
      ? `${lit.bigint}n`
      : typeof lit.value === 'string'
        ? lit.value
        : String(lit.value);
  return { kind: 'expr', expr: cloneNode(key as Expression), name };
}

function expressionOfKey(root: Expression, key: ReadonlyArray<MatchKey>): Expression {
  let acc: Expression = cloneNode(root);
  const rootSpan = spanOf(root);
  for (let i = 0; i < key.length; i++) {
    const k = key[i];
    if (k.kind === 'identifier') {
      acc = {
        type: 'MemberExpression',
        object: acc,
        property: identName(k.name, k.span),
        computed: false,
        optional: false,
        ...rootSpan,
      };
    } else {
      acc = {
        type: 'MemberExpression',
        object: acc,
        property: cloneNode(k.expr),
        computed: true,
        optional: false,
        ...rootSpan,
      };
    }
  }
  return acc;
}

function conjunction(tests: ReadonlyArray<Expression>): Expression {
  let acc = tests[0];
  for (let i = 1; i < tests.length; i++) {
    const next: LogicalExpression = {
      type: 'LogicalExpression',
      operator: '&&',
      left: acc,
      right: tests[i],
      ...spanOf(acc),
    };
    acc = next;
  }
  return acc;
}

function disjunction(tests: ReadonlyArray<Expression>): Expression {
  let acc = tests[0];
  for (let i = 1; i < tests.length; i++) {
    const next: LogicalExpression = {
      type: 'LogicalExpression',
      operator: '||',
      left: acc,
      right: tests[i],
      ...spanOf(acc),
    };
    acc = next;
  }
  return acc;
}

function typeofEquals(value: Expression, typeName: string): BinaryExpression {
  const sp = spanOf(value);
  return {
    type: 'BinaryExpression',
    operator: '===',
    left: {
      type: 'UnaryExpression',
      operator: 'typeof',
      prefix: true,
      argument: value,
      ...sp,
    },
    right: strLit(typeName, sp),
    ...sp,
  };
}

function loweringSyntaxError(message: string, span?: Partial<Span> | null): SyntaxError {
  const pos = span?.loc?.start;
  const err = new SyntaxError(
    pos != null ? `${message} (${pos.line}:${pos.column})` : message,
  ) as SyntaxError & { loc?: { line: number; column: number } };
  if (pos != null) {
    err.loc = pos;
  }
  return err;
}

function checkBinding(
  name: string,
  kind: VariableDeclarationKind,
  seen: Set<string>,
  span: Partial<Span>,
): void {
  if (seen.has(name)) {
    throw loweringSyntaxError(
      `Duplicate variable name '${name}' in match case pattern.`,
      span,
    );
  }
  seen.add(name);
  if (kind === 'var') {
    throw loweringSyntaxError(
      "'var' bindings are not allowed. Use 'const' or 'let'.",
      span,
    );
  }
}

function analyzeObjectProperties(
  rootKey: ReadonlyArray<MatchKey>,
  obj: FlowMatchObjectPattern,
  seen: Set<string>,
): { conditions: Array<Condition>; bindings: Array<MatchBinding> } {
  const conditions: Array<Condition> = [];
  const bindings: Array<MatchBinding> = [];
  const excluded: Array<MatchKey> = [];
  const seenNames = new Set<string>();

  for (let i = 0; i < obj.properties.length; i++) {
    const prop = obj.properties[i];
    const key = keyFromPropKey(prop.key);
    if (seenNames.has(key.name)) {
      throw loweringSyntaxError(
        `Duplicate property name '${key.name}' in match object pattern.`,
        prop.pattern,
      );
    }
    seenNames.add(key.name);
    excluded.push(key);
    if (needsPropExists(prop.pattern)) {
      conditions.push({ kind: 'propExists', key: rootKey, name: key.name });
    }
    const childKey = [...rootKey, key];
    const sub = analyzePattern(prop.pattern, childKey, seen);
    conditions.push(...sub.conditions);
    bindings.push(...sub.bindings);
  }

  if (obj.rest != null && obj.rest.argument != null) {
    checkBinding(
      obj.rest.argument.id.name,
      obj.rest.argument.kind,
      seen,
      obj.rest.argument,
    );
    bindings.push({
      kind: 'objectRest',
      key: rootKey,
      varKind: obj.rest.argument.kind,
      id: cloneNode(obj.rest.argument.id),
      exclude: excluded,
    });
  }

  return { conditions, bindings };
}

function analyzePattern(
  pattern: FlowMatchPattern,
  key: ReadonlyArray<MatchKey>,
  seen: Set<string>,
): { conditions: Array<Condition>; bindings: Array<MatchBinding> } {
  switch (pattern.type) {
    case 'FlowMatchWildcardPattern':
      return { conditions: [], bindings: [] };

    case 'FlowMatchBindingPattern':
      checkBinding(pattern.id.name, pattern.kind, seen, pattern);
      return {
        conditions: [],
        bindings: [
          {
            kind: 'id',
            key,
            varKind: pattern.kind,
            id: cloneNode(pattern.id),
          },
        ],
      };

    case 'FlowMatchAsPattern': {
      if (pattern.pattern.type === 'FlowMatchBindingPattern') {
        throw loweringSyntaxError(
          "Match 'as' patterns are not allowed directly on binding patterns.",
          pattern,
        );
      }
      const inner = analyzePattern(pattern.pattern, key, seen);
      const kind: VariableDeclarationKind = pattern.kind ?? 'const';
      checkBinding(pattern.id.name, kind, seen, pattern);
      inner.bindings.push({
        kind: 'id',
        key,
        varKind: kind,
        id: cloneNode(pattern.id),
      });
      return inner;
    }

    case 'FlowMatchOrPattern': {
      let hasWildcard = false;
      const alternatives: Array<ReadonlyArray<Condition>> = [];
      for (let i = 0; i < pattern.patterns.length; i++) {
        const sub = analyzePattern(pattern.patterns[i], key, seen);
        if (sub.bindings.length > 0) {
          throw loweringSyntaxError(
            "Bindings in match 'or' patterns are not yet supported.",
            pattern,
          );
        }
        if (sub.conditions.length === 0) {
          hasWildcard = true;
        }
        alternatives.push(sub.conditions);
      }
      return {
        conditions: hasWildcard ? [] : [{ kind: 'or', alternatives }],
        bindings: [],
      };
    }

    case 'UnaryExpression': {
      const arg = pattern.argument as unknown as {
        type?: string;
        value?: unknown;
      };
      if (arg.type === 'Literal' && arg.value === 0) {
        throw loweringSyntaxError(
          "'+0' and '-0' are not yet supported in match unary patterns.",
          pattern,
        );
      }
      return {
        conditions: [{ kind: 'eq', key, arg: cloneNode(pattern) }],
        bindings: [],
      };
    }

    case 'Identifier':
      if (pattern.name === 'NaN') {
        return { conditions: [{ kind: 'isNan', key }], bindings: [] };
      }
      return {
        conditions: [{ kind: 'eq', key, arg: cloneNode(pattern) }],
        bindings: [],
      };

    case 'FlowMatchObjectPattern': {
      const sub = analyzeObjectProperties(key, pattern, seen);
      sub.conditions.unshift({ kind: 'object', key });
      return sub;
    }

    case 'FlowMatchInstancePattern': {
      const sub =
        pattern.properties != null
          ? analyzeObjectProperties(key, pattern.properties, seen)
          : { conditions: [], bindings: [] };
      sub.conditions.unshift({
        kind: 'instanceof',
        key,
        constructor: cloneNode(pattern.constructor),
      });
      return sub;
    }

    case 'FlowMatchArrayPattern': {
      const conditions: Array<Condition> = [
        {
          kind: 'array',
          key,
          length: pattern.elements.length,
          atLeast: pattern.rest != null,
        },
      ];
      const bindings: Array<MatchBinding> = [];
      for (let i = 0; i < pattern.elements.length; i++) {
        const elem = pattern.elements[i];
        const indexExpr: Expression = {
          type: 'Literal',
          value: i,
          raw: String(i),
          ...spanOf(elem),
        };
        const childKey: ReadonlyArray<MatchKey> = [
          ...key,
          { kind: 'expr', expr: indexExpr, name: String(i) },
        ];
        const sub = analyzePattern(elem, childKey, seen);
        conditions.push(...sub.conditions);
        bindings.push(...sub.bindings);
      }
      if (pattern.rest != null && pattern.rest.argument != null) {
        checkBinding(
          pattern.rest.argument.id.name,
          pattern.rest.argument.kind,
          seen,
          pattern.rest.argument,
        );
        bindings.push({
          kind: 'arrayRest',
          key,
          varKind: pattern.rest.argument.kind,
          id: cloneNode(pattern.rest.argument.id),
          exclude: pattern.elements.length,
        });
      }
      return { conditions, bindings };
    }

    default:
      return {
        conditions: [{ kind: 'eq', key, arg: cloneNode(pattern as Expression) }],
        bindings: [],
      };
  }
}

function analyzeCases<B>(
  cases: ReadonlyArray<{ readonly pattern: FlowMatchPattern; readonly guard: Expression | null; readonly body: B }>,
): {
  hasBindings: boolean;
  hasWildcard: boolean;
  cases: Array<CaseAnalysis<B>>;
} {
  let hasBindings = false;
  let hasWildcard = false;
  const out: Array<CaseAnalysis<B>> = [];
  for (let i = 0; i < cases.length; i++) {
    const c = cases[i];
    const { conditions, bindings } = analyzePattern(c.pattern, [], new Set());
    if (bindings.length > 0) {
      hasBindings = true;
    }
    const catchesAll = conditions.length === 0 && c.guard == null;
    out.push({ conditions, bindings, guard: c.guard, body: c.body });
    if (catchesAll) {
      hasWildcard = true;
      break;
    }
  }
  return { hasBindings, hasWildcard, cases: out };
}

function testsOfCondition(root: Expression, cond: Condition): Array<Expression> {
  const sp = spanOf(root);
  switch (cond.kind) {
    case 'eq':
      return [
        {
          type: 'BinaryExpression',
          operator: '===',
          left: expressionOfKey(root, cond.key),
          right: cloneNode(cond.arg),
          ...sp,
        },
      ];
    case 'isNan':
      return [
        callExpr(
          memberExpr(identRef('Number', sp), identName('isNaN', sp), sp),
          [expressionOfKey(root, cond.key)],
          sp,
        ),
      ];
    case 'array': {
      const val = expressionOfKey(root, cond.key);
      return [
        callExpr(
          memberExpr(identRef('Array', sp), identName('isArray', sp), sp),
          [cloneNode(val)],
          sp,
        ),
        {
          type: 'BinaryExpression',
          operator: cond.atLeast ? '>=' : '===',
          left: memberExpr(val, identName('length', sp), sp),
          right: {
            type: 'Literal',
            value: cond.length,
            raw: String(cond.length),
            ...sp,
          },
          ...sp,
        },
      ];
    }
    case 'object': {
      const val = expressionOfKey(root, cond.key);
      const isObj = conjunction([
        typeofEquals(cloneNode(val), 'object'),
        {
          type: 'BinaryExpression',
          operator: '!==',
          left: cloneNode(val),
          right: { type: 'Literal', value: null, raw: 'null', ...sp },
          ...sp,
        },
      ]);
      return [disjunction([isObj, typeofEquals(val, 'function')])];
    }
    case 'instanceof':
      return [
        {
          type: 'BinaryExpression',
          operator: 'instanceof',
          left: expressionOfKey(root, cond.key),
          right: cloneNode(cond.constructor),
          ...sp,
        },
      ];
    case 'propExists':
      return [
        {
          type: 'BinaryExpression',
          operator: 'in',
          left: strLit(cond.name, sp),
          right: expressionOfKey(root, cond.key),
          ...sp,
        },
      ];
    case 'or':
      return [
        disjunction(
          cond.alternatives.map(alt => conjunction(testsOfConditions(root, alt))),
        ),
      ];
  }
}

function testsOfConditions(
  root: Expression,
  conditions: ReadonlyArray<Condition>,
): Array<Expression> {
  const out: Array<Expression> = [];
  for (let i = 0; i < conditions.length; i++) {
    out.push(...testsOfCondition(root, conditions[i]));
  }
  return out;
}

function makeVarDecl(
  kind: VariableDeclarationKind,
  id: BindingIdentifier | ObjectPattern,
  init: Expression,
): VariableDeclaration {
  const sp = spanOf(init);
  return {
    type: 'VariableDeclaration',
    kind,
    declare: false,
    declarations: [
      {
        type: 'VariableDeclarator',
        id,
        init,
        definite: false,
        ...sp,
      },
    ],
    ...sp,
  };
}

function statementsOfBindings(
  root: Expression,
  bindings: ReadonlyArray<MatchBinding>,
  genId: GenId,
): Array<Statement> {
  const rootSp = spanOf(root);
  const stmts: Array<Statement> = [];
  for (let i = 0; i < bindings.length; i++) {
    const b = bindings[i];
    if (b.kind === 'id') {
      stmts.push(makeVarDecl(b.varKind, cloneNode(b.id), expressionOfKey(root, b.key)));
    } else if (b.kind === 'arrayRest') {
      stmts.push(
        makeVarDecl(
          b.varKind,
          cloneNode(b.id),
          callExpr(
            memberExpr(expressionOfKey(root, b.key), identName('slice', rootSp), rootSp),
            [
              {
                type: 'Literal',
                value: b.exclude,
                raw: String(b.exclude),
                ...rootSp,
              },
            ],
            rootSp,
          ),
        ),
      );
    } else {
      const props: Array<ObjectPattern['properties'][number]> = b.exclude.map(k => {
        const temp = bindingIdent(genId.id(), rootSp);
        if (k.kind === 'identifier') {
          return {
            type: 'Property',
            key: identName(k.name, k.span),
            value: temp,
            kind: 'init',
            method: false,
            shorthand: false,
            computed: false,
            ...rootSp,
          } as unknown as ObjectPattern['properties'][number];
        }
        return {
          type: 'Property',
          key: cloneNode(k.expr),
          value: temp,
          kind: 'init',
          method: false,
          shorthand: false,
          computed: true,
          ...rootSp,
        } as unknown as ObjectPattern['properties'][number];
      });
      props.push({
        type: 'RestElement',
        argument: cloneNode(b.id),
        ...rootSp,
      } as unknown as ObjectPattern['properties'][number]);
      const pat: ObjectPattern = {
        type: 'ObjectPattern',
        properties: props,
        ...rootSp,
      };
      stmts.push(makeVarDecl(b.varKind, pat, expressionOfKey(root, b.key)));
    }
  }
  return stmts;
}

function makeFallthrough(root: Expression): Statement {
  const sp = spanOf(root);
  const msg: BinaryExpression = {
    type: 'BinaryExpression',
    operator: '+',
    left: strLit(
      "Match: No case succesfully matched. Make exhaustive or add a wildcard case using '_'. Argument: ",
      sp,
    ),
    right: cloneNode(root),
    ...sp,
  };
  return {
    type: 'ThrowStatement',
    argument: callExpr(identRef('Error', sp), [msg], sp),
    ...sp,
  };
}

function makeBlock(fallback: Span, body: Array<Statement>): BlockStatement {
  const sp = body.length > 0 ? spanOf(body[0]) : spanOf(fallback);
  return { type: 'BlockStatement', body, ...sp };
}

function makeIife(
  constructSp: Span,
  body: Array<Statement>,
  param: BindingIdentifier | null,
  arg: Expression | null,
): CallExpression {
  const arrow: ArrowFunctionExpression = {
    type: 'ArrowFunctionExpression',
    id: null,
    generator: false,
    async: false,
    expression: false,
    params: param != null ? [param as FunctionDeclaration['params'][number]] : [],
    body: { type: 'BlockStatement', body, ...constructSp },
    typeParameters: null,
    returnType: null,
    ...constructSp,
  };
  return callExpr(arrow, arg != null ? [arg] : [], constructSp);
}

function lowerMatchExpression(node: FlowMatchExpression, genId: GenId): Expression {
  const constructSp = spanOf(node);
  const analyses = analyzeCases<Expression>(
    node.cases as ReadonlyArray<FlowMatchExpressionCase>,
  );
  const simple = !analyses.hasBindings && isSimpleArgument(node.argument);
  const argSp = spanOf(node.argument);
  const generatedName = simple ? null : genId.id();
  const root: Expression =
    generatedName != null ? identRef(generatedName, argSp) : node.argument;

  if (simple) {
    let acc: Expression = analyses.hasWildcard
      ? analyses.cases.pop()!.body
      : makeIife(constructSp, [makeFallthrough(root)], null, null);
    for (let i = analyses.cases.length - 1; i >= 0; i--) {
      const c = analyses.cases[i];
      const tests = testsOfConditions(root, c.conditions);
      if (c.guard != null) {
        tests.push(c.guard);
      }
      acc = {
        type: 'ConditionalExpression',
        test: conjunction(tests),
        consequent: c.body,
        alternate: acc,
        ...spanOf(c.body),
      };
    }
    return acc;
  }

  const statements: Array<Statement> = [];
  for (let i = 0; i < analyses.cases.length; i++) {
    const c = analyses.cases[i];
    const caseSp = spanOf(c.body);
    const returnStmt: Statement = {
      type: 'ReturnStatement',
      argument: c.body,
      ...caseSp,
    };
    const bodyStmt: Statement =
      c.guard != null
        ? {
            type: 'IfStatement',
            test: c.guard,
            consequent: returnStmt,
            alternate: null,
            ...caseSp,
          }
        : returnStmt;
    const caseBody = statementsOfBindings(root, c.bindings, genId);
    caseBody.push(bodyStmt);
    if (c.conditions.length === 0) {
      if (c.bindings.length === 0) {
        statements.push(caseBody[0]);
      } else {
        statements.push(makeBlock(caseSp, caseBody));
      }
    } else {
      statements.push({
        type: 'IfStatement',
        test: conjunction(testsOfConditions(root, c.conditions)),
        consequent: makeBlock(caseSp, caseBody),
        alternate: null,
        ...caseSp,
      });
    }
  }
  if (!analyses.hasWildcard) {
    statements.push(makeFallthrough(root));
  }
  const param = generatedName != null ? bindingIdent(generatedName, argSp) : null;
  const arg = generatedName != null ? node.argument : null;
  return makeIife(constructSp, statements, param, arg);
}

function lowerMatchStatement(node: FlowMatchStatement, genId: GenId): LabeledStatement {
  const constructSp = spanOf(node);
  const analyses = analyzeCases<Statement>(
    node.cases as ReadonlyArray<FlowMatchStatementCase>,
  );
  const labelName = genId.id();
  const simple = !analyses.hasBindings && isSimpleArgument(node.argument);
  const argSp = spanOf(node.argument);
  const generatedName = simple ? null : genId.id();
  const root: Expression =
    generatedName != null ? identRef(generatedName, argSp) : node.argument;

  const statements: Array<Statement> = [];
  if (generatedName != null) {
    statements.push(
      makeVarDecl('const', bindingIdent(generatedName, argSp), node.argument),
    );
  }
  for (let i = 0; i < analyses.cases.length; i++) {
    const c = analyses.cases[i];
    if (c.body.type !== 'BlockStatement') {
      throw loweringSyntaxError(
        'Match statement case body must be a block.',
        c.body,
      );
    }
    const caseSp = spanOf(c.body);
    const bodyStmts: Array<Statement> = [...c.body.body];
    bodyStmts.push({
      type: 'BreakStatement',
      label: { type: 'Identifier', name: labelName, ...caseSp },
      ...caseSp,
    });
    const guarded: Array<Statement> =
      c.guard != null
        ? [
            {
              type: 'IfStatement',
              test: c.guard,
              consequent: makeBlock(caseSp, bodyStmts),
              alternate: null,
              ...caseSp,
            },
          ]
        : bodyStmts;
    const caseBody = statementsOfBindings(root, c.bindings, genId);
    caseBody.push(...guarded);
    if (c.conditions.length === 0) {
      statements.push(makeBlock(caseSp, caseBody));
    } else {
      statements.push({
        type: 'IfStatement',
        test: conjunction(testsOfConditions(root, c.conditions)),
        consequent: makeBlock(caseSp, caseBody),
        alternate: null,
        ...caseSp,
      });
    }
  }
  if (!analyses.hasWildcard) {
    statements.push(makeFallthrough(root));
  }
  return {
    type: 'LabeledStatement',
    label: { type: 'Identifier', name: labelName, ...constructSp },
    body: makeBlock(constructSp, statements),
    ...constructSp,
  };
}

export function lowerMatchInProgram(program: Program): Program {
  const genId = new GenId('m');
  SimpleTraverser.traverse(program, {
    enter(node) {
      if (node.type === 'Identifier' && typeof node.name === 'string') {
        genId.addUsage(node.name);
      }
    },
    leave() {},
  });

  return SimpleTransform.transformProgram(program, {
    transform(node: ESNode): ESNode | ReadonlyArray<ESNode> | null {
      if (node.type === 'FlowMatchExpression') {
        return lowerMatchExpression(node, genId);
      }
      if (node.type === 'FlowMatchStatement') {
        return lowerMatchStatement(node, genId);
      }
      return node;
    },
  });
}
