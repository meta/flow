/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Rust-layer Flow/TS Babel-7 compatibility lowering on `flow_oxc_ast`.
//!
//! Mirrors `crates/flow_parser/src/babel_adapter/strip_flow.rs`:
//! - Strips `this` parameters from functions.
//! - Clears `VariableDeclarator.definite`.
//! - Strips abstract class members, index signatures, empty-body methods, and class-member decorators.
//! - Unwraps `TSParameterProperty` metadata (`accessibility`/`readonly`/`override`).
//! - Lowers `TSImportEqualsDeclaration` (standalone, exported, and ambient) and `TSExportAssignment`.
//! - Removes `TSNamespaceExportDeclaration`.
//! - Splits mixed value+type `ExportNamedDeclaration` / `ExportFromDeclaration` statements.
//! - Lowers `declare enum` and `declare namespace` / `declare global` to `declare const Name: any`.
//! - Unwraps `x as const` and `TSInstantiationExpression`.

use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_allocator::CloneIn;
use flow_oxc_allocator::GetAllocator;
use flow_oxc_allocator::TakeIn;
use flow_oxc_ast::ast::*;
use flow_oxc_ast::builder::AstBuilder;
use flow_oxc_span::Span;
use flow_oxc_str::Ident;
use flow_oxc_syntax::operator::AssignmentOperator;

use super::visit::MutVisitor;
use super::visit::walk_class;
use super::visit::walk_expression;
use super::visit::walk_function;
use super::visit::walk_statement;
use super::visit::walk_variable_declaration;

struct StripFlow<'a> {
    ast: AstBuilder<'a>,
    ambient: bool,
}

impl<'a> StripFlow<'a> {
    fn make_declare_const_any(
        &self,
        span: Span,
        id_span: Span,
        name: Ident<'a>,
    ) -> VariableDeclaration<'a> {
        let any_ty = TSType::TSAnyKeyword(TSAnyKeyword::boxed(span, &self.ast));
        let annot = TSTypeAnnotation::boxed(span, any_ty, &self.ast);
        let pat =
            BindingPattern::BindingIdentifier(BindingIdentifier::boxed(id_span, name, &self.ast));
        let decl = VariableDeclarator::new(span, pat, Some(annot), None, false, &self.ast);
        VariableDeclaration::new(
            span,
            VariableDeclarationKind::Const,
            ArenaVec::from_array_in([decl], &self.ast),
            true,
            &self.ast,
        )
    }

    fn type_name_to_expression(&self, name: &TSTypeName<'a>) -> Expression<'a> {
        match name {
            TSTypeName::IdentifierReference(id) => {
                Expression::new_identifier(id.span, id.name, &self.ast)
            }
            TSTypeName::QualifiedName(q) => {
                let obj = self.type_name_to_expression(&q.left);
                let prop = IdentifierName::new(q.right.span, q.right.name, &self.ast);
                Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                    q.span, obj, prop, false, &self.ast,
                ))
            }
            TSTypeName::ThisExpression(t) => Expression::new_this_expression(t.span, &self.ast),
        }
    }

    fn lower_import_equals(
        &self,
        imp: &mut TSImportEqualsDeclaration<'a>,
        is_export: bool,
        export_span: Option<Span>,
        out: &mut ArenaVec<'a, Statement<'a>>,
    ) {
        if imp.import_kind == ImportOrExportKind::Type {
            return;
        }
        let span = imp.span;
        if self.ambient {
            let var_decl = self.make_declare_const_any(span, imp.id.span, imp.id.name);
            if is_export {
                out.push(Statement::ExportDeclaration(ExportDeclaration::boxed(
                    export_span.unwrap_or(span),
                    Declaration::VariableDeclaration(ArenaBox::new_in(var_decl, &self.ast)),
                    &self.ast,
                )));
            } else {
                out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                    var_decl, &self.ast,
                )));
            }
            return;
        }

        let (kind, init) = match &mut imp.module_reference {
            TSModuleReference::ExternalModuleReference(ext) => {
                let ref_span = ext.span;
                let callee =
                    Expression::new_identifier(ref_span, Ident::from("require"), &self.ast);
                let arg = Expression::StringLiteral(ArenaBox::new_in(
                    ext.expression.clone_in(self.ast.allocator()),
                    &self.ast,
                ));
                let args = ArenaVec::from_array_in([Argument::from(arg)], &self.ast);
                (
                    VariableDeclarationKind::Const,
                    Expression::new_call_expression(ref_span, callee, None, args, false, &self.ast),
                )
            }
            TSModuleReference::IdentifierReference(id) => (
                VariableDeclarationKind::Var,
                Expression::new_identifier(id.span, id.name, &self.ast),
            ),
            TSModuleReference::QualifiedName(q) => {
                let obj = self.type_name_to_expression(&q.left);
                let prop = IdentifierName::new(q.right.span, q.right.name, &self.ast);
                (
                    VariableDeclarationKind::Var,
                    Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                        q.span, obj, prop, false, &self.ast,
                    )),
                )
            }
        };

        let id = imp.id.take_in(&self.ast);
        let pat = BindingPattern::BindingIdentifier(ArenaBox::new_in(id, &self.ast));
        let decl = VariableDeclarator::new(span, pat, None, Some(init), false, &self.ast);
        let var_decl = VariableDeclaration::boxed(
            span,
            kind,
            ArenaVec::from_array_in([decl], &self.ast),
            false,
            &self.ast,
        );
        if is_export {
            out.push(Statement::ExportDeclaration(ExportDeclaration::boxed(
                export_span.unwrap_or(span),
                Declaration::VariableDeclaration(var_decl),
                &self.ast,
            )));
        } else {
            out.push(Statement::VariableDeclaration(var_decl));
        }
    }

    fn lower_export_assignment(
        &mut self,
        exp: &mut TSExportAssignment<'a>,
        out: &mut ArenaVec<'a, Statement<'a>>,
    ) {
        let span = exp.span;
        if self.ambient {
            let any_ty = TSType::TSAnyKeyword(TSAnyKeyword::boxed(span, &self.ast));
            let annot = TSTypeAnnotation::boxed(span, any_ty, &self.ast);
            out.push(Statement::FlowDeclareModuleExports(
                FlowDeclareModuleExports::boxed(span, annot, &self.ast),
            ));
            return;
        }
        let mut rhs = exp.expression.take_in(&self.ast);
        self.visit_expression(&mut rhs);
        let module_id = Expression::new_identifier(span, Ident::from("module"), &self.ast);
        let exports_id = IdentifierName::new(span, Ident::from("exports"), &self.ast);
        let left = AssignmentTarget::StaticMemberExpression(StaticMemberExpression::boxed(
            span, module_id, exports_id, false, &self.ast,
        ));
        let assign = Expression::new_assignment_expression(
            span,
            AssignmentOperator::Assign,
            left,
            rhs,
            &self.ast,
        );
        out.push(Statement::new_expression_statement(span, assign, &self.ast));
    }

    fn split_export_named(
        &self,
        exp: &mut ExportNamedDeclaration<'a>,
        out: &mut ArenaVec<'a, Statement<'a>>,
    ) -> bool {
        if exp.export_kind == ImportOrExportKind::Type
            || !exp
                .specifiers
                .iter()
                .any(|s| s.export_kind == ImportOrExportKind::Type)
        {
            return false;
        }
        let span = exp.span;
        let specs = exp.specifiers.take_in(&self.ast);
        let mut val_specs = ArenaVec::new_in(&self.ast);
        let mut type_specs = ArenaVec::new_in(&self.ast);
        for mut s in specs {
            if s.export_kind == ImportOrExportKind::Type {
                s.export_kind = ImportOrExportKind::Value;
                type_specs.push(s);
            } else {
                val_specs.push(s);
            }
        }
        if !val_specs.is_empty() {
            out.push(Statement::ExportNamedDeclaration(
                ExportNamedDeclaration::boxed(
                    span,
                    val_specs,
                    ImportOrExportKind::Value,
                    &self.ast,
                ),
            ));
        }
        if !type_specs.is_empty() {
            out.push(Statement::ExportNamedDeclaration(
                ExportNamedDeclaration::boxed(
                    span,
                    type_specs,
                    ImportOrExportKind::Type,
                    &self.ast,
                ),
            ));
        }
        true
    }

    fn split_export_from(
        &self,
        exp: &mut ExportFromDeclaration<'a>,
        out: &mut ArenaVec<'a, Statement<'a>>,
    ) -> bool {
        if exp.export_kind == ImportOrExportKind::Type
            || !exp
                .specifiers
                .iter()
                .any(|s| s.export_kind == ImportOrExportKind::Type)
        {
            return false;
        }
        let span = exp.span;
        let specs = exp.specifiers.take_in(&self.ast);
        let mut val_specs = ArenaVec::new_in(&self.ast);
        let mut type_specs = ArenaVec::new_in(&self.ast);
        for mut s in specs {
            if s.export_kind == ImportOrExportKind::Type {
                s.export_kind = ImportOrExportKind::Value;
                type_specs.push(s);
            } else {
                val_specs.push(s);
            }
        }
        if !val_specs.is_empty() {
            out.push(Statement::ExportFromDeclaration(
                ExportFromDeclaration::boxed(
                    span,
                    val_specs,
                    exp.source.clone_in(self.ast.allocator()),
                    ImportOrExportKind::Value,
                    exp.with_clause.take(),
                    &self.ast,
                ),
            ));
        }
        if !type_specs.is_empty() {
            out.push(Statement::ExportFromDeclaration(
                ExportFromDeclaration::boxed(
                    span,
                    type_specs,
                    exp.source.clone_in(self.ast.allocator()),
                    ImportOrExportKind::Type,
                    None,
                    &self.ast,
                ),
            ));
        }
        true
    }
}

impl<'a> MutVisitor<'a> for StripFlow<'a> {
    fn visit_function(&mut self, func: &mut Function<'a>) {
        func.this_param = None;
        for param in func.params.items.iter_mut() {
            param.accessibility = None;
            param.readonly = false;
            param.r#override = false;
        }
        walk_function(self, func);
    }

    fn visit_variable_declaration(&mut self, decl: &mut VariableDeclaration<'a>) {
        for declarator in decl.declarations.iter_mut() {
            declarator.definite = false;
        }
        walk_variable_declaration(self, decl);
    }

    fn visit_class(&mut self, class: &mut Class<'a>) {
        if self.ambient && class.r#type == ClassType::ClassDeclaration {
            class.declare = true;
        }
        if !class.declare && !self.ambient {
            class.body.body.retain_mut(|elem| match elem {
                ClassElement::TSIndexSignature(_)
                | ClassElement::FlowObjectTypeIndexer(_)
                | ClassElement::FlowObjectTypeCallProperty(_) => false,
                ClassElement::MethodDefinition(m) => {
                    if m.r#type == MethodDefinitionType::TSAbstractMethodDefinition
                        || m.value.r#type == FunctionType::TSEmptyBodyFunctionExpression
                    {
                        return false;
                    }
                    m.decorators.clear();
                    true
                }
                ClassElement::PropertyDefinition(p) => {
                    if p.r#type == PropertyDefinitionType::TSAbstractPropertyDefinition {
                        return false;
                    }
                    p.decorators.clear();
                    true
                }
                ClassElement::AccessorProperty(p) => {
                    if p.r#type == AccessorPropertyType::TSAbstractAccessorProperty {
                        return false;
                    }
                    p.decorators.clear();
                    true
                }
                ClassElement::StaticBlock(_) => true,
            });
        }
        walk_class(self, class);
    }

    fn visit_expression(&mut self, expr: &mut Expression<'a>) {
        walk_expression(self, expr);
        match expr {
            Expression::TSAsExpression(as_expr) => {
                if let TSType::TSTypeReference(tr) = &as_expr.type_annotation
                    && tr.type_arguments.is_none()
                    && let TSTypeName::IdentifierReference(id) = &tr.type_name
                    && id.name.as_str() == "const"
                {
                    *expr = as_expr.expression.take_in(&self.ast);
                }
            }
            Expression::TSTypeAssertion(assert_expr) => {
                if let TSType::TSTypeReference(tr) = &assert_expr.type_annotation
                    && tr.type_arguments.is_none()
                    && let TSTypeName::IdentifierReference(id) = &tr.type_name
                    && id.name.as_str() == "const"
                {
                    *expr = assert_expr.expression.take_in(&self.ast);
                }
            }
            Expression::TSInstantiationExpression(inst) => {
                *expr = inst.expression.take_in(&self.ast);
            }
            _ => {}
        }
    }

    fn visit_statements(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
        let old = stmts.take_in(&self.ast);
        let mut out = ArenaVec::with_capacity_in(old.len(), &self.ast);
        for mut stmt in old {
            match &mut stmt {
                Statement::TSNamespaceExportDeclaration(_) => continue,
                Statement::TSImportEqualsDeclaration(imp) => {
                    self.lower_import_equals(imp, false, None, &mut out);
                    continue;
                }
                Statement::TSExportAssignment(exp) => {
                    self.lower_export_assignment(exp, &mut out);
                    continue;
                }
                Statement::ExportNamedDeclaration(exp) => {
                    if self.split_export_named(exp, &mut out) {
                        continue;
                    }
                }
                Statement::ExportFromDeclaration(exp) => {
                    if self.split_export_from(exp, &mut out) {
                        continue;
                    }
                }
                Statement::TSEnumDeclaration(en) if en.declare || self.ambient => {
                    let var_decl = self.make_declare_const_any(en.span, en.id.span, en.id.name);
                    out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                        var_decl, &self.ast,
                    )));
                    continue;
                }
                Statement::TSNamespaceDeclaration(ns) if ns.declare || self.ambient => {
                    let var_decl = self.make_declare_const_any(ns.span, ns.id.span, ns.id.name);
                    out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                        var_decl, &self.ast,
                    )));
                    continue;
                }
                Statement::TSGlobalDeclaration(g) => {
                    let var_decl =
                        self.make_declare_const_any(g.span, g.span, Ident::from("global"));
                    out.push(Statement::VariableDeclaration(ArenaBox::new_in(
                        var_decl, &self.ast,
                    )));
                    continue;
                }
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
                Statement::ExportDeclaration(exp) => {
                    let exp_span = exp.span;
                    match &mut exp.declaration {
                        Declaration::TSImportEqualsDeclaration(imp) => {
                            self.lower_import_equals(imp, true, Some(exp_span), &mut out);
                            continue;
                        }
                        Declaration::TSEnumDeclaration(en) if en.declare || self.ambient => {
                            let var_decl =
                                self.make_declare_const_any(en.span, en.id.span, en.id.name);
                            exp.declaration = Declaration::VariableDeclaration(ArenaBox::new_in(
                                var_decl, &self.ast,
                            ));
                            out.push(stmt);
                            continue;
                        }
                        Declaration::TSNamespaceDeclaration(ns) if ns.declare || self.ambient => {
                            let var_decl =
                                self.make_declare_const_any(ns.span, ns.id.span, ns.id.name);
                            exp.declaration = Declaration::VariableDeclaration(ArenaBox::new_in(
                                var_decl, &self.ast,
                            ));
                            out.push(stmt);
                            continue;
                        }
                        _ => {}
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

pub fn lower_program<'a>(allocator: &'a Allocator, program: &mut Program<'a>) {
    let mut lowerer = StripFlow {
        ast: AstBuilder::from_program(allocator, program),
        ambient: false,
    };
    lowerer.visit_program(program);
}
