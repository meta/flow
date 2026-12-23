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
    assert.ok(Array.isArray(file.tokens) && file.tokens.length > 0);

    const idNode = file.program.body[0].expression;
    assert.equal(idNode.type, 'Identifier');
    assert.equal(idNode.loc.identifierName, 'test');

    // `export /* hi */ * as ns from "m";` skips block comment when locating `*`,
    // and `ExportNamespaceSpecifier` is registered in `FlowVisitorKeys` for traversal.
    const ns = parse('export /* hi */ * as ns from "m";', { babel: true });
    assert.equal(ns.program.body[0].type, 'ExportNamedDeclaration');
    assert.equal(ns.program.body[0].specifiers[0].type, 'ExportNamespaceSpecifier');
    assert.equal(ns.program.body[0].specifiers[0].start, 16);
    assert.equal(ns.program.body[0].specifiers[0].end, 23);

    const seen = [];
    SimpleTraverser.traverse(ns, {
      enter(n) {
        seen.push(n.type);
      },
      leave() {},
    });
    assert.ok(seen.includes('File'));
    assert.ok(seen.includes('ExportNamespaceSpecifier'));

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
});
