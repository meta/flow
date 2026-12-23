/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering adapter from Flow's forked `flow_oxc_ast` (`0.164.0`) into stock
//! `oxc_ast` (`0.164.0`), stripping Flow/TypeScript type syntax and lowering
//! Flow runtime syntax (hooks, enums, components, records, match) similarly to
//! `flow_parser::babel_adapter`.

pub mod class;
pub mod component_lowering;
pub mod convert;
pub mod enum_lowering;
pub mod error;
pub mod expression;
pub mod gen_id;
pub mod jsx;
pub mod match_lowering;
pub mod pattern;
pub mod record_lowering;
pub mod statement;

use std::collections::HashSet;

use flow_oxc_ast::ast as flow_ast;
use oxc_allocator::Allocator;
use oxc_allocator::GetAllocator;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;
use oxc_ast::builder::AstBuilder;
use oxc_ast::builder::GetAstBuilder;
use oxc_span::Span;

pub use crate::error::LoweringError;
use crate::gen_id::GenId;

/// Runtime helper source for lowered Flow `enum` declarations.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum EnumRuntime {
    /// Emit `require("flow-enums-runtime")`.
    #[default]
    Default,
    /// Emit a unique placeholder identifier `\0flow_enum_runtime_<n>`.
    CustomPlaceholder,
    /// Emit `require("<module>")`.
    Require(String),
    /// Inject `import <id> from "<module>"` at the top of the program.
    Import(String),
}

/// React runtime version targeted when lowering `component` declarations.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ReactRuntimeTarget {
    #[default]
    React18,
    React19,
}

/// Options controlling how `flow_oxc_ast` is lowered into stock `oxc_ast`.
#[derive(Debug, Clone)]
pub struct LoweringOptions {
    pub lower_enums: bool,
    pub enum_runtime: EnumRuntime,
    pub react_runtime_target: ReactRuntimeTarget,
}

impl Default for LoweringOptions {
    fn default() -> Self {
        Self {
            lower_enums: true,
            enum_runtime: EnumRuntime::Default,
            react_runtime_target: ReactRuntimeTarget::React18,
        }
    }
}

/// Bitmask flags describing lowered Flow declarations at a given `Span`.
pub const COMPONENT_FUNCTION_FLAG: u32 = 1 << 0;
pub const HOOK_FUNCTION_FLAG: u32 = 1 << 1;

/// Metadata recorded during lowering for downstream consumers.
#[derive(Debug, Default)]
pub struct LoweringMetadata {
    pub(crate) component_functions: HashSet<Span>,
    pub(crate) hook_functions: HashSet<Span>,
}

impl LoweringMetadata {
    pub fn flags_for_span(&self, span: Span) -> u32 {
        let mut flags = 0;
        if self.component_functions.contains(&span) {
            flags |= COMPONENT_FUNCTION_FLAG;
        }
        if self.hook_functions.contains(&span) {
            flags |= HOOK_FUNCTION_FLAG;
        }
        flags
    }
}

/// Result of lowering a `flow_oxc_ast::Program` into a stock `oxc_ast::Program`.
pub struct LoweredProgram<'b> {
    pub program: oxc::Program<'b>,
    pub metadata: LoweringMetadata,
}

/// Stateful lowering pass from `flow_oxc_ast` into a stock `oxc_allocator::Allocator`.
pub struct Lowerer<'a, 'b> {
    pub(crate) ast: AstBuilder<'b>,
    pub(crate) options: &'a LoweringOptions,
    pub(crate) source_text: &'b str,
    pub(crate) metadata: LoweringMetadata,
    pub(crate) gen_id: GenId,
    pub(crate) next_enum_placeholder: usize,
    pub(crate) imported_enum_runtime: Option<String>,
    pub(crate) error: Option<LoweringError>,
}

impl<'a, 'b> GetAstBuilder<'b> for Lowerer<'a, 'b> {
    type Builder = AstBuilder<'b>;

    fn builder(&self) -> &AstBuilder<'b> {
        &self.ast
    }
}

impl<'a, 'b> GetAllocator<'b> for Lowerer<'a, 'b> {
    fn allocator(&self) -> &'b Allocator {
        self.ast.allocator()
    }
}

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn new(alloc: &'b Allocator, options: &'a LoweringOptions, source_text: &'b str) -> Self {
        let mut gen_id = GenId::new("_flow");
        gen_id.seed_from_source(source_text);
        Self {
            ast: AstBuilder::new_fresh(alloc),
            options,
            source_text,
            metadata: LoweringMetadata::default(),
            gen_id,
            next_enum_placeholder: 0,
            imported_enum_runtime: None,
            error: None,
        }
    }

    pub fn options(&self) -> &'a LoweringOptions {
        self.options
    }

    pub(crate) fn record_error(&mut self, err: LoweringError) {
        if self.error.is_none() {
            self.error = Some(err);
        }
    }

    pub(crate) fn finish(
        self,
        program: oxc::Program<'b>,
    ) -> Result<LoweredProgram<'b>, LoweringError> {
        if let Some(err) = self.error {
            return Err(err);
        }
        Ok(LoweredProgram {
            program,
            metadata: self.metadata,
        })
    }

    pub fn lower_program(
        mut self,
        program: &flow_ast::Program<'_>,
    ) -> Result<LoweredProgram<'b>, LoweringError> {
        let mut directives = ArenaVec::with_capacity_in(program.directives.len(), &self);
        for d in &program.directives {
            directives.push(convert::convert_directive(d, &self));
        }

        let mut body = self.lower_statement_list(&program.body);
        self.maybe_prepend_enum_runtime_import(&mut body);

        let mut flow_comment_owners = Vec::with_capacity(program.comments.len());
        let mut comments = ArenaVec::with_capacity_in(program.comments.len(), &self);
        for c in &program.comments {
            if let Some(converted) = convert::convert_comment(c) {
                flow_comment_owners.push(c.node_id.get());
                comments.push(converted);
            }
        }

        let hashbang = program
            .hashbang
            .as_ref()
            .map(|h| convert::convert_hashbang(h, &self));

        let lowered = oxc::Program::new(
            convert::convert_span(program.span),
            convert::convert_source_type(program.source_type),
            self.source_text,
            comments,
            hashbang,
            directives,
            body,
            &self,
        );
        convert::remap_comment_node_ids(program, &flow_comment_owners, &lowered);

        self.finish(lowered)
    }
}

/// Lower a `flow_oxc_ast::Program` into a stock `oxc_ast::Program` allocated in `alloc`.
pub fn lower_program<'b>(
    alloc: &'b Allocator,
    program: &flow_ast::Program<'_>,
    options: &LoweringOptions,
) -> Result<LoweredProgram<'b>, LoweringError> {
    let source_text = alloc.alloc_str(program.source_text);
    Lowerer::new(alloc, options, source_text).lower_program(program)
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator as FlowAllocator;
    use flow_oxc_parser::Parser as FlowParser;
    use flow_oxc_span::SourceType as FlowSourceType;
    use oxc_semantic::SemanticBuilder;

    use super::*;

    fn parse_and_lower<'b>(
        alloc: &'b Allocator,
        source: &str,
        options: &LoweringOptions,
    ) -> LoweredProgram<'b> {
        let flow_alloc = FlowAllocator::new();
        let source_type = FlowSourceType::mjs().with_flow(true).with_jsx(true);
        let parsed = FlowParser::new(&flow_alloc, source, source_type).parse();
        assert!(
            parsed.diagnostics.is_empty(),
            "unexpected parse errors for `{source}`: {:?}",
            parsed.diagnostics
        );
        lower_program(alloc, &parsed.program, options).expect("lowering should succeed")
    }

    #[test]
    fn strips_flow_types_and_validates_with_stock_oxc_semantic() {
        let src = r#"
// @flow
import type { Foo } from './foo';
import typeof Bar from './bar';
import def, { type T, val as v } from './mod';

type Alias<T> = ?T;
opaque type ID: string = string;
interface I { readonly x: number }
declare var g: number;
declare function f(x: number): string;
declare class C { m(): void }
declare module 'm' { declare export var z: number; }

export type { Alias };
export { type T, v };

export function add<T>(this: Foo, a: number, b?: number = 1): number {
    const x: number = (a as number) + (b ?? 0);
    const el = <div className="a" data-x={x}>{v}</div>;
    return x;
}

hook useCounter(init: number): number {
    return init + 1;
}

class Box<T> implements I {
    readonly x: number = 0;
    declare y: string;
    #secret: number = 1;
    get value(): number { return this.x + this.#secret; }
}
"#;
        let alloc = Allocator::new();
        let lowered = parse_and_lower(&alloc, src, &LoweringOptions::default());

        assert_eq!(lowered.program.body.len(), 5);
        assert!(matches!(
            lowered.program.body[0],
            oxc::Statement::ImportDeclaration(_)
        ));
        assert!(matches!(
            lowered.program.body[1],
            oxc::Statement::ExportNamedDeclaration(_)
        ));
        assert!(matches!(
            lowered.program.body[2],
            oxc::Statement::ExportDeclaration(_)
        ));
        match &lowered.program.body[3] {
            oxc::Statement::FunctionDeclaration(f) => {
                assert_eq!(f.r#type, oxc::FunctionType::FunctionDeclaration);
                assert_eq!(
                    lowered.metadata.flags_for_span(f.span) & HOOK_FUNCTION_FLAG,
                    HOOK_FUNCTION_FLAG
                );
            }
            other => panic!("expected lowered hook FunctionDeclaration, got {other:?}"),
        }
        assert!(matches!(
            lowered.program.body[4],
            oxc::Statement::ClassDeclaration(_)
        ));

        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(
            sem.diagnostics.is_empty(),
            "stock oxc_semantic reported errors: {:?}",
            sem.diagnostics
        );
    }

    #[test]
    fn lowers_import_equals_and_export_assignment_and_drops_empty_type_imports() {
        let src = r#"
import { type OnlyType } from './types';
import './side-effect';
import eq = require('./cjs');
export = eq;
"#;
        let alloc = Allocator::new();
        let lowered = parse_and_lower(&alloc, src, &LoweringOptions::default());
        assert_eq!(lowered.program.body.len(), 3);
        assert!(matches!(
            lowered.program.body[0],
            oxc::Statement::ImportDeclaration(_)
        ));
        assert!(matches!(
            lowered.program.body[1],
            oxc::Statement::VariableDeclaration(_)
        ));
        assert!(matches!(
            lowered.program.body[2],
            oxc::Statement::ExpressionStatement(_)
        ));
    }

    #[test]
    fn keeps_formal_param_initializer_and_chain_expr_and_strips_declare_exports() {
        let src = r#"
declare var x: number;
declare export { x };
declare export * from './types';

function f(a: any, b: number = a ?? 1) {
    return (a?.b!).c + b;
}
"#;
        let alloc = Allocator::new();
        let lowered = parse_and_lower(&alloc, src, &LoweringOptions::default());
        assert_eq!(lowered.program.body.len(), 1);
        match &lowered.program.body[0] {
            oxc::Statement::FunctionDeclaration(f) => {
                assert!(f.params.items[1].initializer.is_some());
                assert!(matches!(
                    f.params.items[1].pattern,
                    oxc::BindingPattern::BindingIdentifier(_)
                ));
                let body = f.body.as_ref().expect("body");
                if let oxc::Statement::ReturnStatement(ret) = &body.statements[0]
                    && let Some(oxc::Expression::BinaryExpression(bin)) = &ret.argument
                    && let oxc::Expression::StaticMemberExpression(outer) = &bin.left
                    && let oxc::Expression::ParenthesizedExpression(paren) = &outer.object
                {
                    assert!(matches!(
                        paren.expression,
                        oxc::Expression::ChainExpression(_)
                    ));
                } else {
                    panic!("expected parenthesized ChainExpression inside (a?.b!).c + b");
                }
            }
            other => panic!("expected FunctionDeclaration, got {other:?}"),
        }
        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(sem.diagnostics.is_empty(), "{:?}", sem.diagnostics);
    }

    #[test]
    fn preserves_comments_through_stock_oxc_codegen() {
        let src = r#"// leading line comment
/** jsdoc comment */
const x: number = /* #__PURE__ */ make(1);
/* webpackChunkName: "a" */
const y = import('./a');
"#;
        let alloc = Allocator::new();
        let lowered = parse_and_lower(&alloc, src, &LoweringOptions::default());
        let code = ::oxc::codegen::Codegen::new().build(&lowered.program).code;
        assert!(
            code.contains("// leading line comment"),
            "missing line comment in codegen output:\n{code}"
        );
        assert!(
            code.contains("/** jsdoc comment */"),
            "missing jsdoc comment in codegen output:\n{code}"
        );
        assert!(
            code.contains("/* #__PURE__ */"),
            "missing pure annotation in codegen output:\n{code}"
        );
        assert!(
            code.contains("webpackChunkName"),
            "missing webpack comment in codegen output:\n{code}"
        );
    }
}
