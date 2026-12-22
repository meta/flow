/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of Flow `enum` declarations into stock `oxc_ast`, mirroring
//! `flow_parser::babel_adapter::enum_lowering`.

use flow_oxc_ast::ast as flow_ast;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;
use oxc_span::Span;

use crate::EnumRuntime;
use crate::Lowerer;
use crate::convert;

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn lower_enum_declaration(
        &mut self,
        en: &flow_ast::TSEnumDeclaration<'_>,
    ) -> oxc::Declaration<'b> {
        if !self.options.lower_enums {
            return oxc::Declaration::TSEnumDeclaration(ArenaBox::new_in(
                self.convert_stock_ts_enum(en),
                self,
            ));
        }
        oxc::Declaration::VariableDeclaration(ArenaBox::new_in(
            self.lower_enum_to_const_decl(en),
            self,
        ))
    }

    pub fn lower_enum_statement_into(
        &mut self,
        en: &flow_ast::TSEnumDeclaration<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        if en.declare {
            return;
        }
        match self.lower_enum_declaration(en) {
            oxc::Declaration::VariableDeclaration(v) => {
                out.push(oxc::Statement::VariableDeclaration(v));
            }
            oxc::Declaration::TSEnumDeclaration(e) => {
                out.push(oxc::Statement::TSEnumDeclaration(e));
            }
            _ => unreachable!(),
        }
    }

    pub fn lower_export_default_enum_into(
        &mut self,
        export_span: Span,
        en: &flow_ast::TSEnumDeclaration<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        if en.declare {
            return;
        }
        if !self.options.lower_enums {
            let decl = self.convert_stock_ts_enum(en);
            let id_ref =
                oxc::ExportDefaultDeclarationKind::Identifier(oxc::IdentifierReference::boxed(
                    convert::convert_span(en.id.span),
                    convert::convert_ident(en.id.name, self),
                    self,
                ));
            out.push(oxc::Statement::TSEnumDeclaration(ArenaBox::new_in(
                decl, self,
            )));
            out.push(oxc::Statement::ExportDefaultDeclaration(
                oxc::ExportDefaultDeclaration::boxed(export_span, id_ref, self),
            ));
            return;
        }
        let var_decl = self.lower_enum_to_const_decl(en);
        out.push(oxc::Statement::VariableDeclaration(ArenaBox::new_in(
            var_decl, self,
        )));
        let id_expr =
            oxc::ExportDefaultDeclarationKind::Identifier(oxc::IdentifierReference::boxed(
                convert::convert_span(en.id.span),
                convert::convert_ident(en.id.name, self),
                self,
            ));
        out.push(oxc::Statement::ExportDefaultDeclaration(
            oxc::ExportDefaultDeclaration::boxed(export_span, id_expr, self),
        ));
    }

    fn lower_enum_to_const_decl(
        &mut self,
        en: &flow_ast::TSEnumDeclaration<'_>,
    ) -> oxc::VariableDeclaration<'b> {
        let construct_span = convert::convert_span(en.span);
        let runtime = self.enum_runtime_expression(construct_span);

        let all_defaulted = en.body.members.iter().all(|m| m.initializer.is_none());
        let mirrored = all_defaulted
            && en
                .body
                .explicit_type
                .is_none_or(|t| t == flow_ast::FlowEnumExplicitType::String);

        let value = if mirrored {
            let mut elements = ArenaVec::with_capacity_in(en.body.members.len(), self);
            for member in &en.body.members {
                let name = self.enum_member_name_js_str(&member.id);
                elements.push(oxc::ArrayExpressionElement::from(
                    convert::make_js_string_literal_expr(name, self),
                ));
            }
            let arr = oxc::Expression::ArrayExpression(oxc::ArrayExpression::boxed(
                construct_span,
                elements,
                self,
            ));
            let mut args = ArenaVec::with_capacity_in(1, self);
            args.push(oxc::Argument::from(arr));
            convert::make_call_expr(
                construct_span,
                convert::make_static_member_expr(construct_span, runtime, "Mirrored", self),
                args,
                self,
            )
        } else {
            let mut properties = ArenaVec::with_capacity_in(en.body.members.len(), self);
            for member in &en.body.members {
                let member_span = convert::convert_span(member.span);
                let key = self.enum_member_property_key(&member.id);
                let prop_val = match &member.initializer {
                    Some(init) => self.lower_expression(init),
                    None => {
                        let name = self.enum_member_name_js_str(&member.id);
                        let mut sym_args = ArenaVec::with_capacity_in(1, self);
                        sym_args.push(oxc::Argument::from(convert::make_js_string_literal_expr(
                            name, self,
                        )));
                        convert::make_call_expr(
                            member_span,
                            convert::make_identifier_expr(member_span, "Symbol", self),
                            sym_args,
                            self,
                        )
                    }
                };
                properties.push(oxc::ObjectPropertyKind::ObjectProperty(
                    oxc::ObjectProperty::boxed(member_span, key, prop_val, false, self),
                ));
            }
            let obj = oxc::Expression::ObjectExpression(oxc::ObjectExpression::boxed(
                construct_span,
                properties,
                self,
            ));
            let mut args = ArenaVec::with_capacity_in(1, self);
            args.push(oxc::Argument::from(obj));
            convert::make_call_expr(construct_span, runtime, args, self)
        };

        self.gen_id.add_usage(en.id.name.as_str());
        let id = oxc::BindingPattern::BindingIdentifier(ArenaBox::new_in(
            convert::convert_binding_identifier(&en.id, self),
            self,
        ));
        self.make_const_decl(construct_span, id, value)
    }

    fn enum_runtime_expression(&mut self, span: Span) -> oxc::Expression<'b> {
        match &self.options.enum_runtime {
            EnumRuntime::Default => {
                let mut args = ArenaVec::with_capacity_in(1, self);
                args.push(oxc::Argument::from(convert::make_string_literal_expr(
                    span,
                    "flow-enums-runtime",
                    self,
                )));
                convert::make_call_expr(
                    span,
                    convert::make_identifier_expr(span, "require", self),
                    args,
                    self,
                )
            }
            EnumRuntime::Require(module) => {
                let mut args = ArenaVec::with_capacity_in(1, self);
                args.push(oxc::Argument::from(convert::make_string_literal_expr(
                    span, module, self,
                )));
                convert::make_call_expr(
                    span,
                    convert::make_identifier_expr(span, "require", self),
                    args,
                    self,
                )
            }
            EnumRuntime::CustomPlaceholder => {
                let idx = self.next_enum_placeholder;
                self.next_enum_placeholder += 1;
                convert::make_identifier_expr(span, &format!("\0flow_enum_runtime_{idx}"), self)
            }
            EnumRuntime::Import(_) => {
                let name = match &self.imported_enum_runtime {
                    Some(existing) => existing.clone(),
                    None => {
                        let fresh = self.gen_id.fresh("enum_runtime");
                        self.imported_enum_runtime = Some(fresh.clone());
                        fresh
                    }
                };
                convert::make_identifier_expr(span, &name, self)
            }
        }
    }

    pub(crate) fn maybe_prepend_enum_runtime_import(
        &self,
        body: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        let Some(local_name) = &self.imported_enum_runtime else {
            return;
        };
        let EnumRuntime::Import(module) = &self.options.enum_runtime else {
            return;
        };
        let span = Span::default();
        let mut specs = ArenaVec::with_capacity_in(1, self);
        specs.push(oxc::ImportDeclarationSpecifier::ImportDefaultSpecifier(
            oxc::ImportDefaultSpecifier::boxed(
                span,
                convert::make_binding_identifier(span, local_name, self),
                self,
            ),
        ));
        let import = oxc::Statement::ImportDeclaration(oxc::ImportDeclaration::boxed(
            span,
            Some(specs),
            convert::make_string_literal(span, module, self),
            None,
            None,
            oxc::ImportOrExportKind::Value,
            self,
        ));
        body.insert(0, import);
    }

    fn enum_member_property_key(
        &self,
        name: &flow_ast::TSEnumMemberName<'_>,
    ) -> oxc::PropertyKey<'b> {
        match name {
            flow_ast::TSEnumMemberName::Identifier(id) => oxc::PropertyKey::StaticIdentifier(
                ArenaBox::new_in(convert::convert_identifier_name(id, self), self),
            ),
            flow_ast::TSEnumMemberName::String(s)
            | flow_ast::TSEnumMemberName::ComputedString(s) => {
                oxc::PropertyKey::StaticStringLiteral(ArenaBox::new_in(
                    convert::convert_string_literal(s, self),
                    self,
                ))
            }
            flow_ast::TSEnumMemberName::ComputedTemplateString(_) => {
                let text = self.enum_member_name_js_str(name);
                oxc::PropertyKey::StaticStringLiteral(ArenaBox::new_in(
                    convert::make_js_string_literal(text, self),
                    self,
                ))
            }
        }
    }

    fn enum_member_name_js_str(&self, name: &flow_ast::TSEnumMemberName<'_>) -> oxc_str::JSStr<'b> {
        match name {
            flow_ast::TSEnumMemberName::Identifier(id) => {
                oxc_str::JSStr::from_str_in(id.name.as_str(), self)
            }
            flow_ast::TSEnumMemberName::String(s)
            | flow_ast::TSEnumMemberName::ComputedString(s) => {
                convert::convert_js_str(s.value, self)
            }
            flow_ast::TSEnumMemberName::ComputedTemplateString(tpl) => match tpl.quasis.first() {
                Some(q) => match q.value.cooked {
                    Some(cooked) => convert::convert_js_str(cooked, self),
                    None => oxc_str::JSStr::from_str_in(q.value.raw.as_str(), self),
                },
                None => oxc_str::JSStr::from_str_in("", self),
            },
        }
    }

    fn convert_stock_ts_enum(
        &mut self,
        en: &flow_ast::TSEnumDeclaration<'_>,
    ) -> oxc::TSEnumDeclaration<'b> {
        let mut members = ArenaVec::with_capacity_in(en.body.members.len(), self);
        for m in &en.body.members {
            let id = match &m.id {
                flow_ast::TSEnumMemberName::Identifier(id) => oxc::TSEnumMemberName::Identifier(
                    ArenaBox::new_in(convert::convert_identifier_name(id, self), self),
                ),
                flow_ast::TSEnumMemberName::String(s) => oxc::TSEnumMemberName::String(
                    ArenaBox::new_in(convert::convert_string_literal(s, self), self),
                ),
                flow_ast::TSEnumMemberName::ComputedString(s) => {
                    oxc::TSEnumMemberName::ComputedString(ArenaBox::new_in(
                        convert::convert_string_literal(s, self),
                        self,
                    ))
                }
                flow_ast::TSEnumMemberName::ComputedTemplateString(tpl) => {
                    let lowered = self.lower_template_literal(tpl);
                    oxc::TSEnumMemberName::ComputedTemplateString(ArenaBox::new_in(lowered, self))
                }
            };
            let initializer = m.initializer.as_ref().map(|e| self.lower_expression(e));
            members.push(oxc::TSEnumMember::new(
                convert::convert_span(m.span),
                id,
                initializer,
                self,
            ));
        }
        let body = oxc::TSEnumBody::new(convert::convert_span(en.body.span), members, self);
        self.gen_id.add_usage(en.id.name.as_str());
        oxc::TSEnumDeclaration::new(
            convert::convert_span(en.span),
            convert::convert_binding_identifier(&en.id, self),
            body,
            en.r#const,
            en.declare,
            self,
        )
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator as FlowAllocator;
    use flow_oxc_parser::Parser as FlowParser;
    use flow_oxc_span::SourceType as FlowSourceType;
    use oxc_allocator::Allocator;
    use oxc_ast::ast as oxc;
    use oxc_semantic::SemanticBuilder;

    use crate::EnumRuntime;
    use crate::LoweringOptions;
    use crate::lower_program;

    fn lower<'b>(alloc: &'b Allocator, src: &str, options: &LoweringOptions) -> oxc::Program<'b> {
        let flow_alloc = FlowAllocator::new();
        let st = FlowSourceType::mjs().with_flow(true).with_jsx(true);
        let parsed = FlowParser::new(&flow_alloc, src, st).parse();
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        let lowered = lower_program(alloc, &parsed.program, options).expect("lowering succeeds");
        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(
            sem.diagnostics.is_empty(),
            "semantic errors: {:?}",
            sem.diagnostics
        );
        lowered.program
    }

    #[test]
    fn lowers_mirrored_initialized_symbol_and_exported_enums() {
        let src = r#"
enum Status { Active, Inactive }
enum Code of number { Ok = 200, NotFound = 404 }
enum Sym of symbol { A, B }
export enum Color of string { Red = 'red', Green = 'green', ... }
export default enum DefaultEnum { X, Y }
"#;
        let alloc = Allocator::new();
        let prog = lower(&alloc, src, &LoweringOptions::default());
        // 5 enums, with `export default enum` split into `const DefaultEnum = ...; export default DefaultEnum;`
        assert_eq!(prog.body.len(), 6);

        // Status -> `const Status = require("flow-enums-runtime").Mirrored(["Active", "Inactive"])`
        match &prog.body[0] {
            oxc::Statement::VariableDeclaration(vd) => {
                assert_eq!(vd.kind, oxc::VariableDeclarationKind::Const);
                match vd.declarations[0].init.as_ref() {
                    Some(oxc::Expression::CallExpression(call)) => {
                        assert!(matches!(
                            &call.callee,
                            oxc::Expression::StaticMemberExpression(m) if m.property.name == "Mirrored"
                        ));
                    }
                    other => panic!("expected Mirrored call, got {other:?}"),
                }
            }
            other => panic!("expected const Status, got {other:?}"),
        }

        // Sym -> `const Sym = require("flow-enums-runtime")({ A: Symbol("A"), B: Symbol("B") })`
        match &prog.body[2] {
            oxc::Statement::VariableDeclaration(vd) => match vd.declarations[0].init.as_ref() {
                Some(oxc::Expression::CallExpression(call)) => match &call.arguments[0] {
                    oxc::Argument::ObjectExpression(obj) => {
                        assert_eq!(obj.properties.len(), 2);
                    }
                    other => panic!("expected object argument for symbol enum, got {other:?}"),
                },
                other => panic!("expected call for symbol enum, got {other:?}"),
            },
            other => panic!("expected const Sym, got {other:?}"),
        }

        // export enum Color -> ExportDeclaration(VariableDeclaration)
        assert!(matches!(prog.body[3], oxc::Statement::ExportDeclaration(_)));
        // export default enum DefaultEnum -> VariableDeclaration + ExportDefaultDeclaration(Identifier)
        assert!(matches!(
            prog.body[4],
            oxc::Statement::VariableDeclaration(_)
        ));
        assert!(matches!(
            &prog.body[5],
            oxc::Statement::ExportDefaultDeclaration(ed)
                if matches!(&ed.declaration, oxc::ExportDefaultDeclarationKind::Identifier(id) if id.name == "DefaultEnum")
        ));
    }

    #[test]
    fn lowers_enum_with_import_runtime() {
        let src = r#"
enum E { /* \1 */ A, B }
const _flow_enum_runtime = 1;
"#;
        let alloc = Allocator::new();
        let opts = LoweringOptions {
            enum_runtime: EnumRuntime::Import("my-enum-runtime".to_owned()),
            ..LoweringOptions::default()
        };
        let prog = lower(&alloc, src, &opts);
        assert_eq!(prog.body.len(), 3);
        assert!(matches!(
            &prog.body[0],
            oxc::Statement::ImportDeclaration(imp) if imp.source.value == "my-enum-runtime"
        ));
        assert!(matches!(
            prog.body[1],
            oxc::Statement::VariableDeclaration(_)
        ));
    }
}
