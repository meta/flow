/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Rust-layer Flow/TS lowering passes for Babel 7 compatibility.
//!
//! Runs directly on the arena-allocated `flow_oxc_ast::ast::Program<'a>` before
//! UTF-8 -> UTF-16 span conversion and raw-transfer serialization, mirroring
//! `crates/flow_parser/src/babel_adapter/`.

pub mod component_lowering;
pub mod enum_lowering;
pub mod match_lowering;
pub mod record_lowering;
pub mod strip_flow;
mod visit;

use flow_oxc_allocator::Allocator;
use flow_oxc_ast::ast::Program;
use flow_oxc_span::Span;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ReactRuntimeTarget {
    #[default]
    React18,
    React19,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct BabelLoweringOptions {
    pub lower_enums: bool,
    pub custom_enum_runtime: bool,
    pub react_runtime_target: ReactRuntimeTarget,
}

#[derive(Debug, Clone)]
pub struct BabelLoweringError {
    pub message: String,
    pub span: Span,
}

impl BabelLoweringError {
    pub fn syntax(span: Span, message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
            span,
        }
    }
}

#[derive(Debug, Default)]
pub struct BabelLoweringMetadata {
    pub component_spans: Vec<Span>,
    pub hook_spans: Vec<Span>,
}

/// Unparseable sentinel identifier emitted by `enum_lowering` when a JS caller
/// supplies a custom `transformOptions.TransformEnumSyntax.getRuntime` callback.
pub const CUSTOM_ENUM_RUNTIME_SENTINEL: &str = "\0__flow_oxc_enum_runtime__";

pub fn lower_program<'a>(
    allocator: &'a Allocator,
    source_text: &str,
    program: &mut Program<'a>,
    options: BabelLoweringOptions,
) -> Result<BabelLoweringMetadata, BabelLoweringError> {
    if options.lower_enums && source_text.contains("enum") {
        enum_lowering::lower_program(allocator, program, options.custom_enum_runtime);
    }

    if source_text.contains("match") {
        match_lowering::lower_program(allocator, program)?;
    }

    let metadata = if source_text.contains("component") || source_text.contains("hook") {
        component_lowering::lower_program(allocator, program, options.react_runtime_target)?
    } else {
        BabelLoweringMetadata::default()
    };

    record_lowering::lower_program(allocator, program);
    strip_flow::lower_program(allocator, program);

    Ok(metadata)
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator;
    use flow_oxc_ast::ast::*;
    use flow_oxc_parser::Parser;
    use flow_oxc_span::SourceType;

    use super::*;

    fn parse_and_lower<'a>(
        allocator: &'a Allocator,
        source: &'a str,
        opts: BabelLoweringOptions,
    ) -> Result<(Program<'a>, BabelLoweringMetadata), BabelLoweringError> {
        let source_type = SourceType::unambiguous().with_flow(true).with_jsx(true);
        let ret = Parser::new(allocator, source, source_type).parse();
        assert!(
            ret.diagnostics.is_empty(),
            "unexpected parse diagnostics: {:?}",
            ret.diagnostics
        );
        let mut program = ret.program;
        let meta = lower_program(allocator, source, &mut program, opts)?;
        Ok((program, meta))
    }

    #[test]
    fn lowers_match_expression_and_statement() {
        let allocator = Allocator::default();
        let src = "const y = match (x) { 1 => 'a', _ => 'b' }; match (f()) { {const a} if (a > 0) => { g(a); } _ => {} }";
        let (prog, _) = parse_and_lower(&allocator, src, BabelLoweringOptions::default())
            .expect("match lowering succeeds");
        assert_eq!(prog.body.len(), 2);
        let Statement::VariableDeclaration(var_decl) = &prog.body[0] else {
            panic!("expected VariableDeclaration");
        };
        assert!(matches!(
            var_decl.declarations[0].init,
            Some(Expression::ConditionalExpression(_))
        ));
        assert!(matches!(prog.body[1], Statement::LabeledStatement(_)));
    }

    #[test]
    fn rejects_invalid_match_patterns() {
        let allocator = Allocator::default();
        for bad in [
            "const y = match (x) { {const a, const a} => a };",
            "const y = match (x) { var a => a };",
            "const y = match (x) { 1 | const a => 1 };",
            "const y = match (x) { (const a) as b => a };",
            "const y = match (x) { -0 => 1 };",
            "const y = match (x) { {a: 1, a: 2} => 1 };",
        ] {
            let err = parse_and_lower(&allocator, bad, BabelLoweringOptions::default())
                .expect_err("expected lowering error");
            assert!(!err.message.is_empty());
        }
    }

    #[test]
    fn lowers_components_react18_with_hoisting_and_react19() {
        let allocator = Allocator::default();
        let src = "const ref_alias = MyComp;\nexport component MyComp(a: number, ref: any) { return <div ref={ref}>{a}</div>; }\nhook useThing(this: any, x: number) { return x; }";
        let (prog18, meta18) = parse_and_lower(
            &allocator,
            src,
            BabelLoweringOptions {
                react_runtime_target: ReactRuntimeTarget::React18,
                ..Default::default()
            },
        )
        .expect("react 18 lowering succeeds");
        assert_eq!(meta18.component_spans.len(), 1);
        assert_eq!(meta18.hook_spans.len(), 1);
        // `const MyComp = React.forwardRef(MyComp_withRef)` hoisted before `ref_alias`!
        let Statement::VariableDeclaration(first_decl) = &prog18.body[0] else {
            panic!("expected hoisted forwardRef VariableDeclaration");
        };
        assert!(matches!(
            &first_decl.declarations[0].id,
            BindingPattern::BindingIdentifier(id) if id.name.as_str() == "MyComp"
        ));
        // Hook's `this` param stripped and lowered to FunctionDeclaration.
        let Some(Statement::FunctionDeclaration(hook_fn)) = prog18.body.last() else {
            panic!("expected lowered hook FunctionDeclaration");
        };
        assert_eq!(hook_fn.r#type, FunctionType::FunctionDeclaration);
        assert!(hook_fn.this_param.is_none());

        let (prog19, meta19) = parse_and_lower(
            &allocator,
            src,
            BabelLoweringOptions {
                react_runtime_target: ReactRuntimeTarget::React19,
                ..Default::default()
            },
        )
        .expect("react 19 lowering succeeds");
        assert_eq!(meta19.component_spans.len(), 1);
        assert!(matches!(prog19.body[0], Statement::VariableDeclaration(_)));
        assert!(matches!(prog19.body[1], Statement::ExportDeclaration(_)));
    }

    #[test]
    fn rejects_invalid_component_rest_pattern() {
        let allocator = Allocator::default();
        let src = "component Bad(...[a, b]: any) { return null; }";
        let err = parse_and_lower(&allocator, src, BabelLoweringOptions::default())
            .expect_err("expected rest pattern error");
        assert!(
            err.message
                .contains("Invalid component rest parameter pattern")
        );
    }

    #[test]
    fn lowers_enums_records_and_strip_flow_constructs() {
        let allocator = Allocator::default();
        let src = concat!(
            "export default enum E { A, B }\n",
            "export { x, type T };\n",
            "declare enum DE { X }\n",
            "declare namespace NS { declare const k: number; }\n",
            "const c = 1 as const;\n",
        );
        let (prog, _) = parse_and_lower(
            &allocator,
            src,
            BabelLoweringOptions {
                lower_enums: true,
                custom_enum_runtime: true,
                react_runtime_target: ReactRuntimeTarget::React19,
            },
        )
        .expect("lowering succeeds");
        // export default enum -> const E = ...; export default E;
        assert!(matches!(prog.body[0], Statement::VariableDeclaration(_)));
        assert!(matches!(
            prog.body[1],
            Statement::ExportDefaultDeclaration(_)
        ));
        // export { x, type T } -> split into 2 ExportNamedDeclarations (value + type)
        assert!(matches!(
            &prog.body[2],
            Statement::ExportNamedDeclaration(e) if e.export_kind == ImportOrExportKind::Value
        ));
        assert!(matches!(
            &prog.body[3],
            Statement::ExportNamedDeclaration(e) if e.export_kind == ImportOrExportKind::Type
        ));
        // declare enum + declare namespace -> declare const
        assert!(matches!(
            &prog.body[4],
            Statement::VariableDeclaration(v) if v.declare
        ));
        assert!(matches!(
            &prog.body[5],
            Statement::VariableDeclaration(v) if v.declare
        ));
        // 1 as const -> 1
        let Statement::VariableDeclaration(c_var) = &prog.body[6] else {
            panic!("expected const VariableDeclaration");
        };
        assert!(matches!(
            c_var.declarations[0].init,
            Some(Expression::NumericLiteral(_))
        ));

        // Direct record lowering unit test on `FlowRecordExpression`
        let mut rec_prog = Parser::new(&allocator, "const r = 0;", SourceType::mjs())
            .parse()
            .program;
        let ast = flow_oxc_ast::builder::AstBuilder::from_program(&allocator, &rec_prog);
        let Statement::VariableDeclaration(var_decl) = &mut rec_prog.body[0] else {
            panic!("expected VariableDeclaration");
        };
        let ctor =
            Expression::new_identifier(flow_oxc_span::SPAN, flow_oxc_str::Ident::from("Rec"), &ast);
        let obj = ObjectExpression::boxed(
            flow_oxc_span::SPAN,
            flow_oxc_allocator::ArenaVec::new_in(&ast),
            &ast,
        );
        var_decl.declarations[0].init = Some(Expression::FlowRecordExpression(
            FlowRecordExpression::boxed(flow_oxc_span::SPAN, ctor, None, obj, &ast),
        ));
        record_lowering::lower_program(&allocator, &mut rec_prog);
        let Statement::VariableDeclaration(var_decl) = &rec_prog.body[0] else {
            panic!("expected VariableDeclaration");
        };
        assert!(matches!(
            var_decl.declarations[0].init,
            Some(Expression::NewExpression(_))
        ));

        // TS dialect: import = require and export =
        let ts_src = "import eq = require('./m');\nexport = eq;\n";
        let ts_ret = Parser::new(&allocator, ts_src, SourceType::ts()).parse();
        assert!(ts_ret.diagnostics.is_empty());
        let mut ts_prog = ts_ret.program;
        lower_program(
            &allocator,
            ts_src,
            &mut ts_prog,
            BabelLoweringOptions::default(),
        )
        .expect("ts lowering succeeds");
        assert!(matches!(ts_prog.body[0], Statement::VariableDeclaration(_)));
        assert!(matches!(ts_prog.body[1], Statement::ExpressionStatement(_)));
    }
}
