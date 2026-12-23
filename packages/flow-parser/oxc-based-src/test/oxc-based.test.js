/**
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

'use strict';

const assert = require('node:assert/strict');
const { describe, it } = require('node:test');
const path = require('node:path');

// Load via package-root subpath entrypoint (`packages/flow-parser/oxc-based.js`),
// mirroring how `require('flow-parser/oxc-based')` resolves in Node & bundlers.
const oxcBased = require('../../oxc-based.js');
const {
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
} = oxcBased;

const EXPECTED_EXPORTS = {
  parse: 'function',
  ParserOptionsKeys: 'object',
  SimpleTraverser: 'function',
  SimpleTraverserSkip: 'object',
  SimpleTraverserBreak: 'object',
  SimpleTransform: 'function',
  getVisitorKeys: 'function',
  isNode: 'function',
  FlowVisitorKeys: 'object',
  astArrayMutationHelpers: 'object',
  astNodeMutationHelpers: 'object',
  mutateESTreeASTForPrettier: 'function',
  Transforms: 'object',
};

describe('flow-parser/oxc-based', () => {
  it('mirrors flow-parser main API surface exactly without restricting package subpaths', () => {
    const actualKeys = Object.keys(oxcBased).sort();
    const expectedKeys = Object.keys(EXPECTED_EXPORTS).sort();
    assert.deepEqual(actualKeys, expectedKeys);

    for (const [name, expectedType] of Object.entries(EXPECTED_EXPORTS)) {
      assert.equal(typeof oxcBased[name], expectedType, `typeof ${name}`);
    }

    // Verify `package.json` does not set `"exports"` (which would break existing
    // extensionless `flow-parser/dist/*` deep imports in downstream repos).
    const pkgJson = require(path.join(__dirname, '..', '..', 'package.json'));
    assert.equal(pkgJson.exports, undefined);
    assert.ok(pkgJson.files.includes('oxc-based.js'));
    assert.ok(pkgJson.files.includes('oxc-based.d.ts'));

    assert.equal(SimpleTraverser.Skip, SimpleTraverserSkip);
    assert.equal(SimpleTraverser.Break, SimpleTraverserBreak);
    assert.ok(SimpleTraverserSkip instanceof Error);
    assert.ok(SimpleTraverserBreak instanceof Error);

    assert.deepEqual(
      Array.from(ParserOptionsKeys).sort(),
      [
        'allowReturnOutsideFunction',
        'babel',
        'enableExperimentalComponentSyntax',
        'enableExperimentalFlowMatchSyntax',
        'enableExperimentalFlowRecordSyntax',
        'flow',
        'oxcTypeFeatureParserRules',
        'reactRuntimeTarget',
        'sourceFilename',
        'sourceType',
        'throwOnParseErrors',
        'tokens',
        'transformOptions',
      ],
    );

    assert.deepEqual(Object.keys(Transforms).sort(), [
      'stripFlowTypes',
      'stripFlowTypesForBabel',
      'transformComponentSyntax',
      'transformEnumSyntax',
      'transformMatchSyntax',
      'transformRecordSyntax',
    ]);

    assert.deepEqual(Object.keys(astArrayMutationHelpers).sort(), [
      'arrayIsEqual',
      'insertInArray',
      'removeFromArray',
      'replaceInArray',
    ]);

    assert.deepEqual(Object.keys(astNodeMutationHelpers).sort(), [
      'deepCloneNode',
      'nodeWith',
      'removeNodeOnParent',
      'replaceNodeOnParent',
      'setParentPointersInDirectChildren',
      'shallowCloneNode',
      'updateAllParentPointers',
    ]);
  });

  it('validates and normalizes options identically to flow-parser without mutating input', () => {
    const opts = Object.freeze({ sourceType: 'unambiguous', flow: undefined });
    const ast = parse('const x = 1;', opts);
    assert.equal(ast.sourceType, 'script');

    assert.throws(
      () => parse('const x = 1;', { flow: 'invalid' }),
      /flow option must be "all", "detect", or "require-pragma"/,
    );
    assert.throws(
      () => parse('const x = 1;', { sourceType: 'commonjs' }),
      /sourceType option must be "script", "module", or "unambiguous" if set/,
    );
    assert.throws(
      () => parse('const x = 1;', { oxcTypeFeatureParserRules: 'wave99' }),
      /oxcTypeFeatureParserRules option must be "off", "wave1", or "wave2" if set/,
    );

    // `.mjs`, `.mts`, `.mjs.flow`, `.mts.flow` infer module sourceType when unset.
    for (const fname of ['mod.mjs', 'mod.mts', 'mod.mjs.flow', 'mod.mts.flow']) {
      assert.equal(
        parse('const x = 1;', { sourceFilename: fname }).sourceType,
        'module',
        `expected module sourceType for ${fname}`,
      );
    }

    // Type-only imports/exports (including default interface & import-equals type) keep `'script'`.
    assert.equal(
      parse('import type { Foo } from "./foo"; export type T = number;', {
        flow: 'all',
      }).sourceType,
      'script',
    );
    const defaultIface = parse('export default interface I {}', { flow: 'all' });
    assert.equal(defaultIface.sourceType, 'script');
    assert.equal(defaultIface.body[0].exportKind, 'type');

    assert.equal(
      parse('export import type A = require("./v");', { sourceFilename: 'a.ts' })
        .sourceType,
      'script',
    );
    assert.equal(parse('import { x } from "./x";').sourceType, 'module');
    assert.equal(parse('export const y = 1;').sourceType, 'module');
    assert.equal(
      parse('const x = 1;', { sourceType: 'module' }).sourceType,
      'module',
    );

    // `allowReturnOutsideFunction`
    const ret = parse('return 42;', {
      sourceType: 'script',
      allowReturnOutsideFunction: true,
    });
    assert.equal(ret.body[0].type, 'ReturnStatement');
  });

  it('produces flow-parser-compatible loc, range, comments, interpreter, docblock, tokens, and errors', () => {
    const ast = parse('/*Block*/ 1; // Line', {
      sourceFilename: 'sample.js',
      tokens: true,
    });
    assert.equal(ast.type, 'Program');
    assert.equal(ast.interpreter, null);
    assert.equal(ast.loc.source, 'sample.js');
    assert.deepEqual(ast.loc.start, { line: 1, column: 0 });
    assert.deepEqual(ast.range, [0, 20]);
    assert.equal(ast.comments.length, 2);
    assert.equal(ast.comments[0].type, 'Block');
    assert.equal(ast.comments[0].value, 'Block');
    assert.deepEqual(ast.comments[0].range, [0, 9]);
    assert.deepEqual(ast.comments[0].loc.start, { line: 1, column: 0 });
    assert.equal(ast.comments[1].type, 'Line');
    assert.equal(ast.comments[1].value, ' Line');
    assert.ok(Array.isArray(ast.tokens));
    assert.equal(ast.tokens[0].type, 'Numeric');
    assert.equal(ast.tokens[0].value, '1');
    assert.deepEqual(ast.tokens[0].range, [10, 11]);
    assert.deepEqual(ast.tokens[0].loc.start, { line: 1, column: 10 });
    assert.deepEqual(ast.errors, []);

    // Escaped identifiers unescape consistently in both JS and Flow modes.
    const escFlow = parse('// @flow\nconst \\u0061: number = 1;', { tokens: true });
    assert.ok(escFlow.tokens.some(t => t.type === 'Identifier' && t.value === 'a'));

    // Interpreter directive (`#!`) maps to `program.interpreter` and is NOT in `comments`.
    const withShebang = parse('#!/usr/bin/env node\n1; /*block*/');
    assert.ok(withShebang.interpreter !== null);
    assert.equal(withShebang.interpreter.type, 'InterpreterDirective');
    assert.equal(withShebang.interpreter.value, '/usr/bin/env node');
    assert.deepEqual(withShebang.interpreter.loc.start, { line: 1, column: 0 });
    assert.equal(withShebang.comments.length, 1);
    assert.equal(withShebang.comments[0].type, 'Block');
    assert.equal(withShebang.comments[0].value, 'block');
    assert.equal(withShebang.tokens, undefined);

    // `throwOnParseErrors` default `true` throws SyntaxError with `.loc`.
    let thrown = null;
    try {
      parse('const a = 1;\nconst = ;');
    } catch (e) {
      thrown = e;
    }
    assert.ok(thrown instanceof SyntaxError);
    assert.equal(thrown.loc.line, 2);

    // `throwOnParseErrors: false` surfaces `{ loc, message, range }`.
    const recovered = parse('const = ;', { throwOnParseErrors: false });
    assert.ok(recovered.errors.length > 0);
    assert.equal(typeof recovered.errors[0].message, 'string');
    assert.equal(recovered.errors[0].loc.start.line, 1);
    assert.ok(Array.isArray(recovered.errors[0].range));
  });

  it('supports babel: true File output, ExportNamespaceSpecifier with comments, traversal, tokens, and errors', () => {
    const file = parse('#! interp\n/*Block*/ test; // Line', {
      babel: true,
      tokens: true,
    });
    assert.equal(file.type, 'File');
    assert.equal(file.program.type, 'Program');
    assert.equal(file.program.interpreter.type, 'InterpreterDirective');
    assert.equal(file.program.interpreter.value, ' interp');
    assert.equal(file.comments.length, 2);
    assert.equal(file.comments[0].type, 'CommentBlock');
    assert.equal(file.comments[0].value, 'Block');
    assert.equal(file.comments[1].type, 'CommentLine');
    assert.equal(file.comments[1].value, ' Line');
    assert.equal('tokens' in file, false);

    const idNode = file.program.body[0].expression;
    assert.equal(idNode.type, 'Identifier');
    assert.equal(idNode.loc.identifierName, 'test');

    // `export /* hi */ * as ns from "m";` skips block comment when locating `*`
    // and emits Babel `StringLiteral` with `extra`.
    const ns = parse('export /* hi */ * as ns from "m";', { babel: true });
    assert.equal(ns.program.body[0].type, 'ExportNamedDeclaration');
    assert.equal(ns.program.body[0].specifiers[0].type, 'ExportNamespaceSpecifier');
    assert.equal(ns.program.body[0].specifiers[0].start, 16);
    assert.equal(ns.program.body[0].specifiers[0].end, 23);
    assert.equal(ns.program.body[0].source.type, 'StringLiteral');
    assert.equal(ns.program.body[0].source.value, 'm');
    assert.deepEqual(ns.program.body[0].source.extra, { rawValue: 'm', raw: '"m"' });

    // `throwOnParseErrors: false` preserves errors on BabelFile.
    const badBabel = parse('const = ;', { babel: true, throwOnParseErrors: false });
    assert.ok(Array.isArray(badBabel.errors) && badBabel.errors.length > 0);

    // `transformOptions.TransformEnumSyntax` runs in babel mode.
    const enumBabel = parse('// @flow\nenum E { A, B }', {
      babel: true,
      transformOptions: { TransformEnumSyntax: { enable: true } },
    });
    assert.equal(enumBabel.program.body[0].type, 'VariableDeclaration');
  });

  it('converts full Babel 7 JS/JSX/Flow AST (literals, directives, classes, components, hooks, enums, match, types)', () => {
    const src = `// @flow
'use strict';
type Obj = { [key: string]: number, ... };
opaque type ID: string = string;
enum Color { Red, Blue }
enum Num of number { One = 1 }
enum Sym of symbol { S }
declare enum DeclE { X }
export { a, type B } from 'm';
export hook useVal(x: number): string { return String(x); }
export default component App(label: string = 'ok', ref: Ref) {
  const c = <div>Hello&nbsp;&amp;&lt;world&gt;</div>;
  const f = (x: number) => match (x) { 1 => 'a', _ => 'b' };
  const p = obj?.prop?.call();
  const imp = import('mod');
  const cast = (x as number) + (y satisfies string) + (z as const);
  const nn = v!;
  return c;
}
component DirectRest(...props: Props) { return <div {...props} />; }
class C<T> extends Base<T> implements I {
  #priv: number = 1;
  pub?: string = 'a';
  #m() {}
  get g() { return 1; }
}
const o = { a: 1, m() {}, get x() { return 2; } };
`;
    const file = parse(src, { babel: true, reactRuntimeTarget: '19' });
    assert.equal(file.type, 'File');
    assert.equal(file.range, undefined);
    assert.equal(file.program.directives.length, 1);
    assert.equal(file.program.directives[0].type, 'Directive');
    assert.equal(file.program.directives[0].value.type, 'DirectiveLiteral');
    assert.equal(file.program.directives[0].value.value, 'use strict');

    const body = file.program.body;
    // type Obj = { [key: string]: number, ... } -> TypeAlias with ObjectTypeAnnotation + ObjectTypeIndexer
    assert.equal(body[0].type, 'TypeAlias');
    assert.equal(body[0].right.type, 'ObjectTypeAnnotation');
    assert.equal(body[0].right.inexact, true);
    assert.equal(body[0].right.indexers[0].id.name, 'key');

    // opaque type ID: string = string -> OpaqueType
    assert.equal(body[1].type, 'OpaqueType');
    assert.equal(body[1].impltype.type, 'StringTypeAnnotation');
    assert.equal(body[1].supertype.type, 'StringTypeAnnotation');

    // Enums -> EnumDeclaration with Flow enum bodies; declare enum -> DeclareVariable
    assert.equal(body[2].type, 'EnumDeclaration');
    assert.equal(body[2].body.type, 'EnumStringBody');
    assert.equal(body[2].body.members[0].type, 'EnumDefaultedMember');
    assert.equal(body[3].type, 'EnumDeclaration');
    assert.equal(body[3].body.type, 'EnumNumberBody');
    assert.equal(body[3].body.members[0].type, 'EnumNumberMember');
    assert.equal(body[3].body.members[0].init.type, 'NumericLiteral');
    assert.equal(body[4].type, 'EnumDeclaration');
    assert.equal(body[4].body.type, 'EnumSymbolBody');
    assert.equal(body[5].type, 'DeclareVariable');

    // Mixed `export { a, type B }` split into value + type ExportNamedDeclarations
    assert.equal(body[6].type, 'ExportNamedDeclaration');
    assert.equal(body[6].exportKind, 'value');
    assert.equal(body[6].specifiers.length, 1);
    assert.equal(body[7].type, 'ExportNamedDeclaration');
    assert.equal(body[7].exportKind, 'type');
    assert.equal(body[7].specifiers.length, 1);

    // export hook -> ExportNamedDeclaration { FunctionDeclaration { __hookDeclaration: true } }
    assert.equal(body[8].type, 'ExportNamedDeclaration');
    assert.equal(body[8].declaration.type, 'FunctionDeclaration');
    assert.equal(body[8].declaration.__hookDeclaration, true);

    // export default component -> ExportDefaultDeclaration { FunctionDeclaration { __componentDeclaration: true } }
    const appFn = body[9].declaration;
    assert.equal(appFn.type, 'FunctionDeclaration');
    assert.equal(appFn.__componentDeclaration, true);
    assert.equal(appFn.params[0].type, 'ObjectPattern');
    assert.equal(appFn.params[0].properties[0].type, 'ObjectProperty');
    assert.equal(appFn.returnType.typeAnnotation.type, 'GenericTypeAnnotation');
    assert.equal(appFn.returnType.typeAnnotation.id.type, 'QualifiedTypeIdentifier');

    // JSX HTML entities decoded
    const jsxText = appFn.body.body[0].declarations[0].init.children[0];
    assert.equal(jsxText.type, 'JSXText');
    assert.equal(jsxText.value, 'Hello\u00a0&<world>');

    // Simple match expression lowered to ConditionalExpression ternary
    const matchBody = appFn.body.body[1].declarations[0].init.body;
    assert.equal(matchBody.type, 'ConditionalExpression');

    // Optional chaining unwrapped to OptionalCallExpression / OptionalMemberExpression
    const optCall = appFn.body.body[2].declarations[0].init;
    assert.equal(optCall.type, 'OptionalCallExpression');
    assert.equal(optCall.callee.type, 'OptionalMemberExpression');

    // import('mod') -> CallExpression { callee: Import }
    const impCall = appFn.body.body[3].declarations[0].init;
    assert.equal(impCall.type, 'CallExpression');
    assert.equal(impCall.callee.type, 'Import');

    // x as T / y satisfies T -> TypeCastExpression; z as const -> Identifier
    const castExpr = appFn.body.body[4].declarations[0].init;
    assert.equal(castExpr.left.left.type, 'TypeCastExpression');
    assert.equal(castExpr.left.right.type, 'TypeCastExpression');
    assert.equal(castExpr.right.type, 'Identifier');

    // v! -> NonNullExpression
    assert.equal(appFn.body.body[5].declarations[0].init.type, 'NonNullExpression');

    // Direct rest param `component DirectRest(...props: Props)` -> `function DirectRest(props: Props)`
    const directRestFn = body[10];
    assert.equal(directRestFn.type, 'FunctionDeclaration');
    assert.equal(directRestFn.params[0].type, 'Identifier');
    assert.equal(directRestFn.params[0].name, 'props');

    // Class nodes
    const cls = body[11];
    assert.equal(cls.type, 'ClassDeclaration');
    assert.equal(cls.superTypeParameters.type, 'TypeParameterInstantiation');
    assert.equal(cls.implements[0].type, 'ClassImplements');
    assert.equal(cls.body.body[0].type, 'ClassPrivateProperty');
    assert.equal(cls.body.body[0].key.type, 'PrivateName');
    assert.equal(cls.body.body[1].type, 'ClassProperty');
    assert.equal(cls.body.body[2].type, 'ClassPrivateMethod');
    assert.equal(cls.body.body[3].type, 'ClassMethod');

    // ObjectExpression nodes
    const objProps = body[12].declarations[0].init.properties;
    assert.equal(objProps[0].type, 'ObjectProperty');
    assert.equal(objProps[1].type, 'ObjectMethod');
    assert.equal(objProps[1].kind, 'method');
    assert.equal(objProps[2].type, 'ObjectMethod');
    assert.equal(objProps[2].kind, 'get');
  });

  it('handles adversarial Babel 7 edge cases (entities, ambient exports, enums, components, match errors, chains)', () => {
    // 1. Prototype-safe JSX entity decoding + invalid/surrogate code points -> U+FFFD
    const jsx = parse('<div>&toString;&constructor;&#xD800;&#x110000;</div>', { babel: true });
    assert.equal(
      jsx.program.body[0].expression.children[0].value,
      '&toString;&constructor;\ufffd\ufffd',
    );

    // 2. Ambient declarations & exports (no raw TS nodes, no double declare, sourceType: 'script')
    const amb = parse(
      `// @flow
declare export default number;
declare export hook useFoo(x: number): string;
declare export type T = mixed | empty;
declare export interface I { a: number }
declare export * from "M";
declare export * as Ns from "M";
declare export { a } from "M";
declare class DC extends Base implements Impl { x: number; m(a: string): void; }
declare namespace A.B {}
`,
      { babel: true },
    );
    assert.equal(amb.program.sourceType, 'script');
    assert.equal(amb.program.body[0].type, 'DeclareExportDeclaration');
    assert.equal(amb.program.body[0].default, true);
    assert.equal(amb.program.body[0].declaration.type, 'NumberTypeAnnotation');
    assert.equal(amb.program.body[1].type, 'DeclareExportDeclaration');
    assert.equal(amb.program.body[1].declaration.type, 'DeclareFunction');
    assert.equal(amb.program.body[1].declaration.id.typeAnnotation.typeAnnotation.params.length, 1);
    assert.equal(amb.program.body[2].type, 'DeclareExportDeclaration');
    assert.equal(amb.program.body[2].declaration.type, 'TypeAlias');
    assert.equal(amb.program.body[2].declaration.right.types[0].type, 'MixedTypeAnnotation');
    assert.equal(amb.program.body[2].declaration.right.types[1].type, 'EmptyTypeAnnotation');
    assert.equal(amb.program.body[3].type, 'DeclareExportDeclaration');
    assert.equal(amb.program.body[3].declaration.type, 'InterfaceDeclaration');
    assert.equal(amb.program.body[4].type, 'DeclareExportAllDeclaration');
    assert.equal(amb.program.body[5].type, 'DeclareExportDeclaration');
    assert.equal(amb.program.body[5].specifiers[0].type, 'ExportNamespaceSpecifier');
    assert.equal(amb.program.body[6].type, 'DeclareExportDeclaration');
    assert.equal(amb.program.body[7].type, 'DeclareClass');
    assert.equal(amb.program.body[7].implements.length, 1);
    assert.equal(amb.program.body[7].body.properties.length, 2);
    assert.equal(amb.program.body[8].type, 'DeclareVariable');
    assert.equal(amb.program.body[8].id.type, 'Identifier');
    assert.equal(amb.program.body[8].id.name, 'A');

    // 3. export import = require("y") + export import z = A.B
    const tsImpEq = parse('export import x = require("y");\nexport import z = A.B;\nexport import type T = require("y");', {
      babel: true,
      sourceFilename: 'a.ts',
    });
    assert.equal(tsImpEq.program.body.length, 2);
    assert.equal(tsImpEq.program.body[0].declaration.type, 'VariableDeclaration');
    assert.equal(tsImpEq.program.body[0].declaration.kind, 'const');
    assert.equal(tsImpEq.program.body[1].declaration.kind, 'var');

    // 4. Custom Babel AST getRuntime() in TransformEnumSyntax
    const customEnum = parse('// @flow\nenum E { A, B }', {
      babel: true,
      transformOptions: {
        TransformEnumSyntax: {
          enable: true,
          getRuntime: () => ({
            type: 'CallExpression',
            callee: { type: 'Identifier', name: 'require' },
            arguments: [{ type: 'StringLiteral', value: '$InternalEnum' }],
          }),
        },
      },
    });
    assert.equal(customEnum.program.body[0].type, 'VariableDeclaration');
    assert.equal(
      customEnum.program.body[0].declarations[0].init.callee.object.arguments[0].value,
      '$InternalEnum',
    );

    // 5. Negative numeric enum member + unknown members `...`
    const negEnum = parse('// @flow\nenum E { A = -1, B = 2, ... }', { babel: true });
    assert.equal(negEnum.program.body[0].body.type, 'EnumNumberBody');
    assert.equal(negEnum.program.body[0].body.hasUnknownMembers, true);
    assert.equal(negEnum.program.body[0].body.members[0].type, 'EnumNumberMember');
    assert.equal(negEnum.program.body[0].body.members[0].init.type, 'NumericLiteral');
    assert.equal(negEnum.program.body[0].body.members[0].init.value, -1);

    // 6. Decorated class members omit member decorators; AssignmentPattern clean; a?.b!.c chain termination
    const clsDec = parse('// @flow\nclass C { @d1 prop; @d2 method(a = 1) {} }\nconst r = a?.b!.c;', {
      babel: true,
    });
    assert.equal(clsDec.program.body[0].body.body[0].decorators, undefined);
    assert.equal(clsDec.program.body[0].body.body[1].decorators, undefined);
    const assignParam = clsDec.program.body[0].body.body[1].params[0];
    assert.equal(assignParam.type, 'AssignmentPattern');
    assert.equal(assignParam.decorators, undefined);
    const chain = clsDec.program.body[1].declarations[0].init;
    assert.equal(chain.type, 'MemberExpression');
    assert.equal(chain.object.type, 'NonNullExpression');
    assert.equal(chain.object.expression.type, 'OptionalMemberExpression');

    // 7. Component rest pattern validation & spread-first props type order
    assert.throws(
      () => parse('// @flow\ncomponent C(...[a, b]: Props) { return a; }', { babel: true }),
      /Invalid component rest parameter pattern/,
    );
    const compSpread = parse('// @flow\ncomponent C(a: number, ...rest: Props) { return a; }', {
      babel: true,
    });
    const compProps = compSpread.program.body[0].params[0].typeAnnotation.typeAnnotation.typeParameters.params[0].properties;
    assert.equal(compProps[0].type, 'ObjectTypeSpreadProperty');
    assert.equal(compProps[1].type, 'ObjectTypeProperty');

    // 8. Match semantic rejections (or-bindings, duplicate bindings, var bindings, -0, as-on-binding, dup keys)
    for (const bad of [
      '// @flow\nconst r = match (x) { { a: const v } | { b: const v } => v, _ => 0 };',
      '// @flow\nconst r = match (x) { { a: const v, b: const v } => v, _ => 0 };',
      '// @flow\nconst r = match (x) { var a => a };',
      '// @flow\nconst r = match (x) { -0 => 1, _ => 2 };',
      '// @flow\nconst r = match (x) { const a as b => a + b };',
      '// @flow\nconst r = match (x) { { a: 1, "a": 2 } => 0, _ => 1 };',
    ]) {
      assert.throws(() => parse(bad, { babel: true }), SyntaxError, `should reject: ${bad}`);
    }

    // 9. U+2028 line terminator in comment before `* as ns`
    const ns2028 = parse('export // *\u2028 * as ns from "m";', { babel: true });
    assert.equal(ns2028.program.body[0].specifiers[0].start, 13);

    // 10. ImportSpecifier.importKind is null for value imports
    const impSpec = parse('import { a } from "m";', { babel: true });
    assert.equal(impSpec.program.body[0].specifiers[0].importKind, null);

    // 11. stripFlowTypes strips FlowHookDeclaration return/typeParameters/this
    const hookAst = parse('// @flow\nhook useFoo<T>(this: Ctx, x: T): T { return x; }');
    const strippedHook = Transforms.stripFlowTypes(hookAst);
    assert.equal(strippedHook.body[0].typeParameters, null);
    assert.equal(strippedHook.body[0].returnType, null);
    assert.equal(strippedHook.body[0].params.length, 1);
  });

  it('handles docblock extraction safely without prototype collisions', () => {
    const ctor = parse(
      '/**\n * @constructor\n * @toString\n * @__proto__\n */\nfunction Foo() {}',
    );
    assert.ok(ctor.docblock !== null);
    assert.deepEqual(ctor.docblock.directives.constructor, ['']);
    assert.deepEqual(ctor.docblock.directives.toString, ['']);
    assert.deepEqual(ctor.docblock.directives.__proto__, ['']);

    const email = parse(
      '/* Contact dev@constructor.io\n * @flow\n */\nconst x: number = 1;',
    );
    assert.equal(email.docblock.directives.constructor, undefined);
    assert.deepEqual(email.docblock.directives.flow, ['']);

    assert.equal(parse('const x = 1;').docblock, null);
    assert.equal(parse('const x = 1; /* after */').docblock, null);
    assert.equal(parse('// @flow\nconst x: number = 1;').docblock, null);
  });

  it('parses Flow, TS, JSX, Unicode/UTF-16 locations, BigInt, RegExp, and WTF-8 lone surrogates', () => {
    const flowCode = `/* @flow */
import type { Foo } from './foo';
type Opt = ?string;
type CompT = component(foo: string, ...rest: Props) renders? Item;
type SpreadObj = { readonly foo?: string, writeonly bar: number, ...Other, ... };
type InlineIface = interface extends A { foo: string };
type OptIdx = T?.[K];
opaque type ID: string = string;
declare module.exports: SpreadObj;
enum Color of string { Red = 'red', Blue = 'blue' }
component Button(label: string, ...rest: SpreadObj) renders Item {
  const out = match (label) {
    'a' | 'b' => 1,
    { k: const v, ... } if (v > 0) => v,
    [1, ...const tail] as whole => tail.length,
    _ => 2,
  };
  return <div />;
}
export type { ID };
`;
    const ast = parse(flowCode, { sourceFilename: 'app.js' });
    assert.equal(ast.docblock.directives.flow[0], '');
    const seen = new Set();
    SimpleTraverser.traverse(ast, {
      enter(node) {
        seen.add(node.type);
      },
      leave() {},
    });
    for (const expected of [
      'FlowNullableType',
      'FlowComponentType',
      'FlowRendersType',
      'FlowObjectType',
      'FlowInterfaceType',
      'FlowOptionalIndexedAccessType',
      'FlowObjectTypeProperty',
      'FlowObjectTypeSpreadProperty',
      'FlowOpaqueTypeDeclaration',
      'FlowDeclareModuleExports',
      'FlowComponentDeclaration',
      'FlowMatchExpression',
    ]) {
      assert.ok(seen.has(expected), `expected ${expected}`);
    }

    // Unicode 1/2/3/4-byte UTF-8 -> UTF-16 code-unit locations
    const unicode = "'foo1';\n'foo\\u00a7';\n'foo\u00a7';\n'foo\u2014';\n'foo\ud83d\udea6';\n";
    const uniAst = parse(unicode);
    const lits = uniAst.body.map(s => s.expression);
    assert.deepEqual(lits[2].loc.start, { line: 3, column: 0 });
    assert.deepEqual(lits[2].loc.end, { line: 3, column: 6 });
    assert.deepEqual(lits[4].loc.start, { line: 5, column: 0 });
    assert.deepEqual(lits[4].loc.end, { line: 5, column: 7 });

    // BigInt, RegExp, lone surrogate
    const litsAst = parse(
      'const b = 12345678901234567890n; const r = /ab+/gi; const s = "\\uD800x";',
    );
    assert.equal(litsAst.body[0].declarations[0].init.value, 12345678901234567890n);
    assert.ok(litsAst.body[1].declarations[0].init.value instanceof RegExp);
    assert.equal(litsAst.body[2].declarations[0].init.value.charCodeAt(0), 0xd800);
  });

  it('supports SimpleTraverser, SimpleTransform, BigInt/RegExp deepCloneNode, and parent-clean mutateESTreeASTForPrettier', () => {
    const ast = parse('function f(a) { return a?.b?.(); } export { "a" as "b" } from "m";');
    assert.equal(isNode(ast), true);
    assert.equal(isNode(null), false);
    assert.equal(isNode({}), false);
    assert.ok(getVisitorKeys(ast).includes('body'));
    assert.throws(
      () => getVisitorKeys({ type: 'NonExistentNode' }),
      /No visitor keys found for node type "NonExistentNode"/,
    );

    // Skip & Break
    const visited = [];
    SimpleTraverser.traverse(ast, {
      enter(node) {
        visited.push(node.type);
        if (node.type === 'FunctionDeclaration') {
          throw SimpleTraverser.Skip;
        }
      },
      leave() {},
    });
    assert.deepEqual(visited.slice(0, 2), ['Program', 'FunctionDeclaration']);

    const broken = [];
    SimpleTraverser.traverse(ast, {
      enter(node) {
        broken.push(node.type);
        if (node.type === 'BlockStatement') {
          throw SimpleTraverser.Break;
        }
      },
      leave() {},
    });
    assert.ok(broken.includes('BlockStatement'));
    assert.ok(!broken.includes('ReturnStatement'));

    // deepCloneNode handles BigInt & RegExp without throwing or corrupting RegExp
    const bigAndRegex = parse('const n = 1n; const r = /abc/gi;');
    const clonedLit = astNodeMutationHelpers.deepCloneNode(bigAndRegex);
    assert.equal(clonedLit.body[0].declarations[0].init.value, 1n);
    assert.ok(clonedLit.body[1].declarations[0].init.value instanceof RegExp);
    assert.equal(clonedLit.body[1].declarations[0].init.value.flags, 'gi');

    // mutateESTreeASTForPrettier: zero `.parent` leaks anywhere (including replaced ChainExpression),
    // and string ExportSpecifier `"a" as "b"` keeps distinct ranges.
    const cloned = astNodeMutationHelpers.deepCloneNode(ast);
    const origExportedRange = [...cloned.body[1].specifiers[0].exported.range];
    mutateESTreeASTForPrettier(cloned);
    const retArg = cloned.body[0].body.body[0].argument;
    assert.equal(retArg.type, 'OptionalCallExpression');
    assert.equal(retArg.callee.type, 'OptionalMemberExpression');
    SimpleTraverser.traverse(cloned, {
      enter(n) {
        assert.equal(n.parent, undefined, `unexpected .parent leak on ${n.type}`);
      },
      leave() {},
    });
    assert.deepEqual(cloned.body[1].specifiers[0].exported.range, origExportedRange);
  });

  it('supports all 6 Transforms accurately on Oxc+Flow ASTs', () => {
    // 1. stripFlowTypes
    const typed = parse(
      `// @flow
import type { Foo } from './foo';
import { type T, val } from './bar';
type Alias = number;
opaque type ID = string;
declare component DComp(x: string);
export default interface DefaultI {}
function add(this: C, a: number, b?: string): number {
  const el = <Comp<string> />;
  const inst = fn<number>;
  return (a as number) + val;
}
export type { Alias };
export { val };
`,
    );
    const stripped = Transforms.stripFlowTypes(typed);
    assert.equal(stripped.body.length, 3);
    assert.equal(stripped.body[0].type, 'ImportDeclaration');
    assert.equal(stripped.body[0].specifiers.length, 1);
    assert.equal(stripped.body[1].type, 'FunctionDeclaration');
    assert.equal(stripped.body[1].params.length, 2); // `this` param stripped
    assert.equal(stripped.body[1].returnType, null);
    assert.equal(
      stripped.body[1].body.body[0].declarations[0].init.openingElement.typeArguments,
      null,
    );
    assert.equal(
      stripped.body[1].body.body[1].declarations[0].init.type,
      'Identifier',
    );
    assert.equal(stripped.body[1].body.body[2].argument.left.type, 'Identifier');
    assert.equal(stripped.body[2].type, 'ExportNamedDeclaration');

    // TS function overload declarations stripped cleanly
    const tsOverload = Transforms.stripFlowTypes(
      parse('export function f(x: number): void; export function f(x: any) {}', {
        sourceFilename: 'a.ts',
      }),
    );
    assert.equal(tsOverload.body.length, 1);

    // 2. stripFlowTypesForBabel preserves supported types and downgrades unsupported ones
    const babelStripped = Transforms.stripFlowTypesForBabel(
      parse(
        '// @flow\ntype X = T[K]; function f(this: C, a: number): string { return ""; }',
      ),
    );
    assert.equal(babelStripped.body.length, 2);
    assert.equal(babelStripped.body[0].typeAnnotation.type, 'TSAnyKeyword');
    assert.equal(babelStripped.body[1].params.length, 1); // `this` stripped, `a: number` kept
    assert.ok(babelStripped.body[1].params[0].typeAnnotation !== null);

    // 3. transformEnumSyntax: mirrored string, explicit number, symbol enum, and export default enum
    const enumAst = parse(
      `// @flow
enum Dir { Up, Down }
enum Sym of symbol { A, B }
export default enum Def { X, Y }
`,
    );
    const enumOut = Transforms.transformEnumSyntax(enumAst);
    assert.equal(enumOut.body[0].declarations[0].id.name, 'Dir');
    assert.equal(enumOut.body[0].declarations[0].init.callee.property.name, 'Mirrored');
    // Symbol enum must use Symbol("A"), NOT Mirrored
    assert.equal(enumOut.body[1].declarations[0].id.name, 'Sym');
    assert.equal(enumOut.body[1].declarations[0].init.callee.type, 'CallExpression');
    const symPropVal = enumOut.body[1].declarations[0].init.arguments[0].properties[0].value;
    assert.equal(symPropVal.type, 'CallExpression');
    assert.equal(symPropVal.callee.name, 'Symbol');
    // `export default enum Def` splits into `const Def = ...; export default Def;`
    assert.equal(enumOut.body[2].type, 'VariableDeclaration');
    assert.equal(enumOut.body[2].declarations[0].id.name, 'Def');
    assert.equal(enumOut.body[3].type, 'ExportDefaultDeclaration');
    assert.equal(enumOut.body[3].declaration.type, 'Identifier');
    assert.equal(enumOut.body[3].declaration.name, 'Def');

    // 4. transformComponentSyntax: rest ObjectPattern splicing, shorthand default, React 18 ref,
    //    and `export default component` with `ref` splitting cleanly.
    const compAst = parse(
      `// @flow
component Greeting(name: string = 'hi', ...{ a, b }: Props) { return name; }
component WithRef(label: string, ref: Ref) { return ref; }
export default component DefaultWithRef(ref: Ref) { return ref; }
`,
    );
    const compOut = Transforms.transformComponentSyntax(compAst);
    assert.equal(compOut.body[0].type, 'FunctionDeclaration');
    const gProps = compOut.body[0].params[0].properties;
    assert.equal(gProps[0].shorthand, true);
    assert.equal(gProps.length, 3); // `name`, `a`, `b` (spliced, no invalid RestElement{ObjectPattern})
    assert.equal(gProps[1].type, 'Property');
    // React 18 `ref` wraps in React.forwardRef
    assert.equal(compOut.body[1].type, 'VariableDeclaration');
    assert.equal(compOut.body[1].declarations[0].init.callee.property.name, 'forwardRef');
    assert.equal(compOut.body[1].declarations[0].init.arguments[0].params.length, 2);
    // `export default component DefaultWithRef(ref: Ref)` splits into `const` + `export default DefaultWithRef`
    assert.equal(compOut.body[2].type, 'VariableDeclaration');
    assert.equal(compOut.body[2].declarations[0].id.name, 'DefaultWithRef');
    assert.equal(compOut.body[3].type, 'ExportDefaultDeclaration');
    assert.equal(compOut.body[3].declaration.type, 'Identifier');
    assert.equal(compOut.body[3].declaration.name, 'DefaultWithRef');

    // 5. transformRecordSyntax uses real Oxc `constructor` field
    const recAst = parse('// @flow\nconst r = x;');
    const rDecl = recAst.body[0].declarations[0];
    rDecl.init = {
      type: 'FlowRecordExpression',
      constructor: rDecl.init,
      typeArguments: null,
      properties: {
        type: 'ObjectExpression',
        properties: [],
        start: 0,
        end: 0,
        range: [0, 0],
        loc: rDecl.loc,
      },
      start: rDecl.init.start,
      end: rDecl.init.end,
      range: rDecl.init.range,
      loc: rDecl.init.loc,
    };
    const recOut = Transforms.transformRecordSyntax(recAst);
    assert.equal(recOut.body[0].declarations[0].init.type, 'NewExpression');
    assert.equal(recOut.body[0].declarations[0].init.callee.name, 'x');

    // 6. transformMatchSyntax: bindings before guard, guard fallthrough, FlowMatchAsPattern (`id`/`kind`),
    //    FlowMatchInstancePattern (`constructor`), object rest excluding matched keys, NaN, exhaustive throw
    const matchAst = parse(
      `// @flow
const res = match (x) {
  NaN => -1,
  { k: const v, ...const rest } if (v > 0) => rest,
  [1, ...const tail] as let whole => whole,
  Foo { a: 1 } => 42,
};
match (res) {
  1 => { foo(); }
  _ => { bar(); }
}
`,
    );
    const matchOut = Transforms.transformMatchSyntax(matchAst);
    const matchIifeBody = matchOut.body[0].declarations[0].init.callee.body.body;
    // Case 0: NaN uses Number.isNaN(...)
    assert.equal(matchIifeBody[0].test.type, 'CallExpression');
    assert.equal(matchIifeBody[0].test.callee.property.name, 'isNaN');
    // Case 1: bindings declared BEFORE guard `IfStatement` inside consequent
    const guardedBlock = matchIifeBody[1].consequent.body;
    assert.equal(guardedBlock[0].type, 'VariableDeclaration'); // `const v`
    assert.equal(guardedBlock[1].type, 'VariableDeclaration'); // `const { k: _$omit_0, ...rest }`
    assert.equal(guardedBlock[1].declarations[0].id.type, 'ObjectPattern');
    assert.equal(guardedBlock[2].type, 'IfStatement'); // `if (v > 0) { return rest; }`
    // Case 2: FlowMatchAsPattern uses `id` & `kind: 'let'`
    const asBlock = matchIifeBody[2].consequent.body;
    assert.equal(asBlock[1].kind, 'let');
    assert.equal(asBlock[1].declarations[0].id.name, 'whole');
    // Case 3: FlowMatchInstancePattern uses `constructor` (`Foo`)
    assert.equal(matchIifeBody[3].test.left.operator, 'instanceof');
    assert.equal(matchIifeBody[3].test.left.right.name, 'Foo');
    // Non-exhaustive match ends with ThrowStatement
    assert.equal(matchIifeBody[4].type, 'ThrowStatement');
    // Match statement uses LabeledStatement for break-on-match
    assert.equal(matchOut.body[1].type, 'LabeledStatement');
  });

  it('recovers automatically after a WASM trap and handles large files (memory.grow)', () => {
    const { execFileSync } = require('node:child_process');
    const inlineWasmBase64 = require('../../dist/FlowOxcParserWASM.js');
    const inlineMod = new WebAssembly.Module(Buffer.from(inlineWasmBase64, 'base64'));
    const inlineInst = new WebAssembly.Instance(inlineMod, {});
    assert.ok(
      inlineInst.exports.memory.buffer.byteLength >= 4 * 1024 * 1024,
      `expected >= 4 MiB WASM stack, got ${inlineInst.exports.memory.buffer.byteLength} bytes`,
    );

    const deep = '('.repeat(20000) + '1' + ')'.repeat(20000);
    assert.throws(
      () => parse(deep, { flow: 'all' }),
      (err) => err instanceof WebAssembly.RuntimeError || err instanceof RangeError,
    );

    const ok = parse('const afterTrap = 123;');
    assert.equal(ok.body[0].declarations[0].id.name, 'afterTrap');

    // Exercise both stack-overflow failure modes deterministically:
    // - small V8 stack (`--stack-size=256`) throws `RangeError` inside WASM
    // - large V8 stack (`--stack-size=3072`) overflows the 4 MiB WASM shadow stack (`WebAssembly.RuntimeError`)
    const entryPath = require.resolve('../../oxc-based.js');
    const childScript = `
      const assert = require('node:assert/strict');
      const { parse } = require(process.argv[1]);
      const expected = process.argv[2] === 'RuntimeError' ? WebAssembly.RuntimeError : RangeError;
      const deep = '('.repeat(20000) + '1' + ')'.repeat(20000);
      assert.throws(() => parse(deep, { flow: 'all' }), expected);
      const ok = parse('const afterTrap = 123;');
      assert.equal(ok.body[0].declarations[0].id.name, 'afterTrap');
    `;
    execFileSync(process.execPath, ['--stack-size=256', '-e', childScript, entryPath, 'RangeError']);
    execFileSync(process.execPath, [
      '--stack-size=3072',
      '-e',
      childScript,
      entryPath,
      'RuntimeError',
    ]);

    // ~1.7 MB Flow file forces WASM memory.grow
    const lines = ['// @flow'];
    for (let i = 0; i < 20000; i++) {
      lines.push(
        `export function fn_${i}(x: ?number, y: { a: string, ... }): number { return ${i}; }`,
      );
    }
    const bigAst = parse(lines.join('\n'));
    assert.equal(bigAst.body.length, 20000);
    assert.equal(bigAst.body[19999].declaration.id.name, 'fn_19999');
    assert.equal(bigAst.body[19999].loc.start.line, 20001);
  });

  it('initializes WASM without calling fs.readFileSync (safe when fs is mocked)', () => {
    const fs = require('node:fs');
    const loaderPath = require.resolve('../../dist/oxc-based/src/wasmLoader.js');
    const savedCache = require.cache[loaderPath];
    delete require.cache[loaderPath];
    // Load a fresh wasmLoader instance (uninitialized WASM), then mock fs.readFileSync
    // before the first parse call — mirroring Jest tests that mock `fs` after module load.
    const freshLoader = require(loaderPath);

    const origReadFileSync = fs.readFileSync;
    fs.readFileSync = () => {
      throw new Error('fs.readFileSync must not be called for default inline WASM');
    };
    try {
      const flowRes = freshLoader.parseRawInternal('test.js', 'const x: number = 1;', {
        flow: 'all',
        sourceType: 'module',
      });
      assert.equal(flowRes.fatalError, false);
      assert.equal(flowRes.data.errors.length, 0);

      const jsRes = freshLoader.parseRawInternal('test.js', 'const x = 1;', {
        flow: 'require-pragma',
        sourceType: 'module',
      });
      assert.equal(jsRes.fatalError, false);
      assert.equal(jsRes.data.errors.length, 0);
    } finally {
      fs.readFileSync = origReadFileSync;
      if (savedCache) {
        require.cache[loaderPath] = savedCache;
      } else {
        delete require.cache[loaderPath];
      }
    }
  });

  it('handles Rust-layer Babel lowering adversarial edge cases cleanly', () => {
    // 1. PrivateInExpression recursion: class overload stripped + match & `as const` lowered
    const privTs = parse(
      'class C { #x; m() { return #x in class { foo(): void; foo() {} }; } }',
      { babel: true, sourceFilename: 'a.ts' },
    );
    const innerCls = privTs.program.body[0].body.body[1].body.body[0].argument.right;
    assert.equal(innerCls.body.body.length, 1);

    const privMatch = parse(
      '// @flow\nclass C { #x; m(a: any) { return #x in (match (a) { 1 => ({}), _ => ({}) }); } }',
      { babel: true },
    );
    assert.equal(
      privMatch.program.body[0].body.body[1].body.body[0].argument.right.type,
      'ConditionalExpression',
    );

    // 2. React 18 forwardRef hoisting for JSX element names and `export { MyComp }`
    const jsxHoist = parse(
      '// @flow\nconst el = <MyComp />;\ncomponent MyComp(ref: any) { return <div ref={ref} />; }',
      { babel: true, reactRuntimeTarget: '18' },
    );
    assert.equal(jsxHoist.program.body[0].declarations[0].id.name, 'MyComp');

    const expHoist = parse(
      '// @flow\nexport { MyComp };\ncomponent MyComp(ref: any) { return <div ref={ref} />; }',
      { babel: true, reactRuntimeTarget: '18' },
    );
    assert.equal(expHoist.program.body[0].declarations[0].id.name, 'MyComp');

    // 3. Nested component & hook inside component parameter initializer
    const nestedComp = parse(
      '// @flow\ncomponent Outer(f: any = () => { component Inner() { return <div />; } hook useInner() { return 1; } return <Inner />; }) { return f(); }',
      { babel: true, reactRuntimeTarget: '19' },
    );
    const initBody = nestedComp.program.body[0].params[0].properties[0].value.right.body.body;
    assert.equal(initBody[0].type, 'FunctionDeclaration');
    assert.equal(initBody[0].__componentDeclaration, true);
    assert.equal(initBody[1].type, 'FunctionDeclaration');
    assert.equal(initBody[1].__hookDeclaration, true);

    // 4. Match UsageCollector avoids `$$gen$m*` in patterns, imports, assignments, updates, JSX
    const colPat = parse('// @flow\nconst r = match (f()) { const $$gen$m0 => 1 };', {
      babel: true,
    });
    assert.notEqual(
      colPat.program.body[0].declarations[0].init.callee.params[0].name,
      '$$gen$m0',
    );
    const colImp = parse(
      '// @flow\nimport $$gen$m0 from "x";\nconst r = match (f()) { $$gen$m0 => 1, _ => 2 };',
      { babel: true },
    );
    assert.notEqual(
      colImp.program.body[1].declarations[0].init.callee.params[0].name,
      '$$gen$m0',
    );
    const colUpd = parse('// @flow\nconst r = match (f()) { _ => $$gen$m0++ };', {
      babel: true,
    });
    assert.notEqual(
      colUpd.program.body[0].declarations[0].init.callee.params[0].name,
      '$$gen$m0',
    );
    const colJsx = parse('// @flow\nconst el = match (f()) { 1 => <$$gen$m0 />, _ => null };', {
      babel: true,
    });
    assert.notEqual(
      colJsx.program.body[0].declarations[0].init.callee.params[0].name,
      '$$gen$m0',
    );

    // 5. Lone surrogate string keys preserved in match & enum lowering
    const surrMatch = parse(
      '// @flow\nconst r = match (x) { { "\\uD800": 1, "\\uD801": const b } => b, _ => 0 };',
      { babel: true },
    );
    const inTest = surrMatch.program.body[0].declarations[0].init.callee.body.body[0].test.right;
    assert.equal(inTest.left.value.charCodeAt(0), 0xd801);

    const surrEnum = parse('// @flow\nenum E { "\\uD800" }\nenum S of symbol { "\\uD801" }', {
      babel: true,
      transformOptions: { TransformEnumSyntax: { enable: true } },
    });
    assert.equal(
      surrEnum.program.body[0].declarations[0].init.arguments[0].elements[0].value.charCodeAt(0),
      0xd800,
    );
    assert.equal(
      surrEnum.program.body[1].declarations[0].init.arguments[0].properties[0].value.arguments[0].value.charCodeAt(
        0,
      ),
      0xd801,
    );

    // 6. `declare export default enum` lowers to DeclareExportDeclaration(DeclareVariable)
    const declDefEnum = parse('// @flow\ndeclare export default enum E { A, B }', {
      babel: true,
    });
    assert.equal(declDefEnum.program.body[0].type, 'DeclareExportDeclaration');
    assert.equal(declDefEnum.program.body[0].default, true);
    assert.equal(declDefEnum.program.body[0].declaration.type, 'DeclareVariable');

    // 7. `hasUnknownMembers` comes from AST, immune to comments
    const enumCommentTrue = parse('// @flow\nenum E { A, ... // more\n}', { babel: true });
    assert.equal(enumCommentTrue.program.body[0].body.hasUnknownMembers, true);
    const enumCommentFalse = parse('// @flow\nenum E { A, // ...\n}', { babel: true });
    assert.equal(enumCommentFalse.program.body[0].body.hasUnknownMembers, false);

    // 8. Custom enum runtime sentinel cannot collide with user identifiers & respects `enable: false`
    const userIdent = parse('// @flow\nconst $FlowOxcEnumRuntime$ = 42;', {
      babel: true,
      transformOptions: {
        TransformEnumSyntax: {
          enable: true,
          getRuntime: () => ({ type: 'Identifier', name: 'CustomRT' }),
        },
      },
    });
    assert.equal(userIdent.program.body[0].declarations[0].id.name, '$FlowOxcEnumRuntime$');

    // 9. Ambient `declare module` enums & classes preserved as ambient; non-ambient TS namespace kept; nested TS enum lowered
    const declMod = parse(
      'declare module "m" { export enum E { A } export class C { m(): void; } }',
      {
        babel: true,
        sourceFilename: 'a.d.ts',
        transformOptions: { TransformEnumSyntax: { enable: true } },
      },
    );
    const modBody = declMod.program.body[0].body.body;
    assert.equal(modBody[0].type, 'DeclareExportDeclaration');
    assert.equal(modBody[0].declaration.type, 'DeclareVariable');
    assert.equal(modBody[1].type, 'DeclareExportDeclaration');
    assert.equal(modBody[1].declaration.type, 'DeclareClass');
    assert.equal(modBody[1].declaration.body.properties.length, 1);

    const nestedEnum = parse(
      'enum E { A = (() => { enum Inner { X = 1 } return Inner.X; })() }',
      {
        babel: true,
        sourceFilename: 'a.ts',
        transformOptions: { TransformEnumSyntax: { enable: true } },
      },
    );
    const innerEnumStmt =
      nestedEnum.program.body[0].declarations[0].init.arguments[0].properties[0].value.callee.body
        .body[0];
    assert.equal(innerEnumStmt.type, 'VariableDeclaration');

    // 10. Component props type parity on `ref` + rest, unannotated object rest, empty object rest
    const refObjRest = parse(
      '// @flow\ncomponent Foo(ref: any, ...{ a }: Props) { return <div ref={ref}>{a}</div>; }',
      { babel: true, reactRuntimeTarget: '18' },
    );
    assert.equal(
      refObjRest.program.body[1].params[0].typeAnnotation.typeAnnotation.id.name,
      'Props',
    );
    const refIdentRest = parse(
      '// @flow\ncomponent Foo(ref: any, ...rest: Props) { return <div ref={ref} {...rest} />; }',
      { babel: true, reactRuntimeTarget: '18' },
    );
    assert.equal(
      refIdentRest.program.body[1].params[0].typeAnnotation.typeAnnotation.id.name,
      'Props',
    );
    const unannotObjRest = parse('// @flow\ncomponent Foo(...{ a }) { return <div>{a}</div>; }', {
      babel: true,
      reactRuntimeTarget: '19',
    });
    assert.equal(
      unannotObjRest.program.body[0].params[0].typeAnnotation.typeAnnotation.type,
      'AnyTypeAnnotation',
    );
    const emptyObjRest = parse(
      '// @flow\ncomponent Foo(ref: any, ...{}: Props) { return <div ref={ref} />; }',
      { babel: true, reactRuntimeTarget: '18' },
    );
    assert.equal(
      emptyObjRest.program.body[1].params[0].typeAnnotation.typeAnnotation.id.name,
      'Props',
    );

    // 11. TS `<const>1` unwrapped & `export default interface` marked `exportKind: 'type'`
    const tsConst = parse('const x = <const>1;\nexport default interface Foo { a: number }', {
      babel: true,
      sourceFilename: 'a.ts',
    });
    assert.equal(tsConst.program.body[0].declarations[0].init.type, 'NumericLiteral');
    assert.equal(tsConst.program.body[1].exportKind, 'type');

    // 12. Match large numeric key uses JS Number::toString() (`1e+21`)
    const bigNumMatch = parse('// @flow\nconst r = match (x) { { 1e21: const a } => a, _ => 0 };', {
      babel: true,
    });
    const bigKeyIn =
      bigNumMatch.program.body[0].declarations[0].init.callee.body.body[0].test.right;
    assert.equal(bigKeyIn.left.value, '1e+21');
    assert.throws(
      () => parse('// @flow\nconst r = match (x) { { 1e21: 1, "1e+21": 2 } => 1 };', { babel: true }),
      /Duplicate property name/,
    );
  });
});
