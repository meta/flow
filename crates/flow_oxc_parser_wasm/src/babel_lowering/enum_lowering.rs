/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of Flow `enum` declarations when `TransformEnumSyntax.enable` is set.

use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_allocator::TakeIn;
use flow_oxc_ast::ast::*;
use flow_oxc_ast::builder::AstBuilder;
use flow_oxc_span::GetSpan;
use flow_oxc_span::Span;
use flow_oxc_str::Ident;
use flow_oxc_str::JSStr;

use super::CUSTOM_ENUM_RUNTIME_SENTINEL;
use super::visit::MutVisitor;
use super::visit::walk_statement;

struct EnumLowerer<'a> {
    ast: AstBuilder<'a>,
    custom_runtime: bool,
    ambient: bool,
}

impl<'a> EnumLowerer<'a> {
    fn runtime_expr(&self, span: Span) -> Expression<'a> {
        if self.custom_runtime {
            return Expression::new_identifier(
                span,
                Ident::from(CUSTOM_ENUM_RUNTIME_SENTINEL),
                &self.ast,
            );
        }
        let callee = Expression::new_identifier(span, Ident::from("require"), &self.ast);
        let arg = Expression::new_string_literal(
            span,
            JSStr::from("flow-enums-runtime"),
            None,
            &self.ast,
        );
        let args = ArenaVec::from_array_in([Argument::from(arg)], &self.ast);
        Expression::new_call_expression(span, callee, None, args, false, &self.ast)
    }

    fn member_name_js_str(&self, id: &TSEnumMemberName<'a>) -> JSStr<'a> {
        match id {
            TSEnumMemberName::Identifier(ident) => {
                JSStr::from_str_in(ident.name.as_str(), &self.ast)
            }
            TSEnumMemberName::String(lit) | TSEnumMemberName::ComputedString(lit) => lit.value,
            TSEnumMemberName::ComputedTemplateString(tpl) => {
                if tpl.quasis.len() == 1 {
                    if let Some(cooked) = tpl.quasis[0].value.cooked {
                        return cooked;
                    }
                    return JSStr::from_str_in(tpl.quasis[0].value.raw.as_str(), &self.ast);
                }
                let joined: String = tpl
                    .quasis
                    .iter()
                    .map(|q| {
                        q.value
                            .cooked
                            .map(|c| c.display().to_string())
                            .unwrap_or_else(|| q.value.raw.as_str().to_string())
                    })
                    .collect();
                JSStr::from_str_in(&joined, &self.ast)
            }
        }
    }

    fn member_key(&self, id: TSEnumMemberName<'a>) -> PropertyKey<'a> {
        match id {
            TSEnumMemberName::Identifier(ident) => PropertyKey::StaticIdentifier(ident),
            TSEnumMemberName::String(lit) | TSEnumMemberName::ComputedString(lit) => {
                PropertyKey::StaticStringLiteral(lit)
            }
            TSEnumMemberName::ComputedTemplateString(tpl) => {
                PropertyKey::from(Expression::TemplateLiteral(tpl))
            }
        }
    }

    fn build_enum_var_decl(&mut self, en: &mut TSEnumDeclaration<'a>) -> VariableDeclaration<'a> {
        // Recurse into member initializers so nested enums inside TS enum initializers are lowered.
        for member in en.body.members.iter_mut() {
            if let Some(init) = &mut member.initializer {
                self.visit_expression(init);
            }
        }

        let span = en.span;
        let explicit_type = en.body.explicit_type;
        let all_defaulted = en.body.members.iter().all(|m| m.initializer.is_none());
        let mirrored = all_defaulted
            && (explicit_type.is_none() || explicit_type == Some(FlowEnumExplicitType::String));

        let runtime = self.runtime_expr(span);
        let init = if mirrored {
            let mut elements = ArenaVec::with_capacity_in(en.body.members.len(), &self.ast);
            for member in en.body.members.iter() {
                let js_str = self.member_name_js_str(&member.id);
                elements.push(ArrayExpressionElement::from(
                    Expression::new_string_literal(member.span, js_str, None, &self.ast),
                ));
            }
            let arr = Expression::new_array_expression(span, elements, &self.ast);
            let mirrored_ident = IdentifierName::new(span, Ident::from("Mirrored"), &self.ast);
            let callee = Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                span,
                runtime,
                mirrored_ident,
                false,
                &self.ast,
            ));
            let args = ArenaVec::from_array_in([Argument::from(arr)], &self.ast);
            Expression::new_call_expression(span, callee, None, args, false, &self.ast)
        } else {
            let mut members = en.body.members.take_in(&self.ast);
            let mut props = ArenaVec::with_capacity_in(members.len(), &self.ast);
            for member in members.drain(..) {
                let m_span = member.span;
                let js_str = self.member_name_js_str(&member.id);
                let key = self.member_key(member.id);
                let value = if let Some(init_expr) = member.initializer {
                    init_expr
                } else if explicit_type == Some(FlowEnumExplicitType::Symbol) {
                    let str_arg = Expression::new_string_literal(m_span, js_str, None, &self.ast);
                    let sym_callee =
                        Expression::new_identifier(m_span, Ident::from("Symbol"), &self.ast);
                    let sym_args = ArenaVec::from_array_in([Argument::from(str_arg)], &self.ast);
                    Expression::new_call_expression(
                        m_span, sym_callee, None, sym_args, false, &self.ast,
                    )
                } else {
                    Expression::new_string_literal(m_span, js_str, None, &self.ast)
                };
                props.push(ObjectPropertyKind::ObjectProperty(ObjectProperty::boxed(
                    m_span, key, value, false, &self.ast,
                )));
            }
            let obj = Expression::new_object_expression(span, props, &self.ast);
            let args = ArenaVec::from_array_in([Argument::from(obj)], &self.ast);
            Expression::new_call_expression(span, runtime, None, args, false, &self.ast)
        };

        let id_ident = en.id.take_in(&self.ast);
        let id_pat = BindingPattern::BindingIdentifier(ArenaBox::new_in(id_ident, &self.ast));
        let declarator = VariableDeclarator::new(span, id_pat, None, Some(init), false, &self.ast);
        let decls = ArenaVec::from_array_in([declarator], &self.ast);
        VariableDeclaration::new(
            span,
            VariableDeclarationKind::Const,
            decls,
            false,
            &self.ast,
        )
    }
}

impl<'a> MutVisitor<'a> for EnumLowerer<'a> {
    fn visit_statements(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
        let old = stmts.take_in(&self.ast);
        let mut out = ArenaVec::with_capacity_in(old.len(), &self.ast);
        for mut stmt in old {
            match &mut stmt {
                Statement::TSExternalModuleDeclaration(m) => {
                    let prev = self.ambient;
                    self.ambient = true;
                    if let Some(body) = &mut m.body {
                        self.visit_statements(&mut body.body);
                    }
                    self.ambient = prev;
                    out.push(stmt);
                    continue;
                }
                Statement::TSEnumDeclaration(en) if !en.declare && !self.ambient => {
                    let var_decl = self.build_enum_var_decl(en);
                    out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                        var_decl, &self.ast,
                    )));
                    continue;
                }
                Statement::ExportDeclaration(exp) => {
                    if let Declaration::TSEnumDeclaration(en) = &mut exp.declaration
                        && !en.declare
                        && !self.ambient
                    {
                        let var_decl = self.build_enum_var_decl(en);
                        exp.declaration =
                            Declaration::VariableDeclaration(ArenaBox::new_in(var_decl, &self.ast));
                        out.push(stmt);
                        continue;
                    }
                }
                Statement::ExportDefaultDeclaration(exp) => {
                    let exp_span = exp.span;
                    if let ExportDefaultDeclarationKind::TSEnumDeclaration(en) =
                        &mut exp.declaration
                        && !en.declare
                        && !self.ambient
                    {
                        let id_span = en.id.span();
                        let id_name = en.id.name;
                        let var_decl = self.build_enum_var_decl(en);
                        out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                            var_decl, &self.ast,
                        )));
                        let ident_ref = Expression::new_identifier(id_span, id_name, &self.ast);
                        let export_default = ExportDefaultDeclaration::boxed(
                            exp_span,
                            ExportDefaultDeclarationKind::from(ident_ref),
                            &self.ast,
                        );
                        out.push(Statement::ExportDefaultDeclaration(export_default));
                        continue;
                    }
                }
                _ => {}
            }
            walk_statement(self, &mut stmt);
            out.push(stmt);
        }
        *stmts = out;
    }
}

pub fn lower_program<'a>(
    allocator: &'a Allocator,
    program: &mut Program<'a>,
    custom_runtime: bool,
) {
    let mut lowerer = EnumLowerer {
        ast: AstBuilder::from_program(allocator, program),
        custom_runtime,
        ambient: false,
    };
    lowerer.visit_program(program);
}
