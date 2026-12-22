/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of JavaScript, TypeScript, and Flow statements, declarations, and
//! module declarations into stock `oxc_ast`, stripping type-only syntax.

use flow_oxc_ast::ast as flow_ast;
use flow_oxc_span::GetSpan;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;
use oxc_span::Span;
use oxc_syntax::operator::AssignmentOperator;

use crate::Lowerer;
use crate::LoweringError;
use crate::convert;

impl<'a, 'b> Lowerer<'a, 'b> {
    pub fn lower_statement_list(
        &mut self,
        stmts: &[flow_ast::Statement<'_>],
    ) -> ArenaVec<'b, oxc::Statement<'b>> {
        let mut out = ArenaVec::with_capacity_in(stmts.len(), self);
        for s in stmts {
            self.lower_statement_into(s, &mut out);
        }
        out
    }

    pub fn lower_function_body(
        &mut self,
        body: &flow_ast::FunctionBody<'_>,
    ) -> oxc::FunctionBody<'b> {
        let mut directives = ArenaVec::with_capacity_in(body.directives.len(), self);
        for d in &body.directives {
            directives.push(convert::convert_directive(d, self));
        }
        let statements = self.lower_statement_list(&body.statements);
        oxc::FunctionBody::new(
            convert::convert_span(body.span),
            directives,
            statements,
            self,
        )
    }

    pub fn lower_block_statement(
        &mut self,
        block: &flow_ast::BlockStatement<'_>,
    ) -> oxc::BlockStatement<'b> {
        let body = self.lower_statement_list(&block.body);
        oxc::BlockStatement::new(convert::convert_span(block.span), body, self)
    }

    /// Lower a single statement in a position requiring exactly one `oxc::Statement`
    /// (e.g. `if` consequent, loop body). If a statement strips away to nothing,
    /// emit an `EmptyStatement`.
    pub fn lower_single_statement(&mut self, stmt: &flow_ast::Statement<'_>) -> oxc::Statement<'b> {
        let span = convert::convert_span(stmt.span());
        let mut stmts = ArenaVec::new_in(self);
        self.lower_statement_into(stmt, &mut stmts);
        match stmts.len() {
            0 => oxc::Statement::EmptyStatement(oxc::EmptyStatement::boxed(span, self)),
            1 => stmts.pop().expect("len is 1"),
            _ => oxc::Statement::BlockStatement(oxc::BlockStatement::boxed(span, stmts, self)),
        }
    }

    pub fn lower_statement_into(
        &mut self,
        stmt: &flow_ast::Statement<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        match stmt {
            flow_ast::Statement::BlockStatement(b) => {
                let lowered = self.lower_block_statement(b);
                out.push(oxc::Statement::BlockStatement(ArenaBox::new_in(
                    lowered, self,
                )));
            }
            flow_ast::Statement::BreakStatement(b) => {
                let label = b
                    .label
                    .as_ref()
                    .map(|l| convert::convert_label_identifier(l, self));
                out.push(oxc::Statement::BreakStatement(oxc::BreakStatement::boxed(
                    convert::convert_span(b.span),
                    label,
                    self,
                )));
            }
            flow_ast::Statement::ContinueStatement(c) => {
                let label = c
                    .label
                    .as_ref()
                    .map(|l| convert::convert_label_identifier(l, self));
                out.push(oxc::Statement::ContinueStatement(
                    oxc::ContinueStatement::boxed(convert::convert_span(c.span), label, self),
                ));
            }
            flow_ast::Statement::DebuggerStatement(d) => {
                out.push(oxc::Statement::DebuggerStatement(
                    oxc::DebuggerStatement::boxed(convert::convert_span(d.span), self),
                ));
            }
            flow_ast::Statement::DoWhileStatement(dw) => {
                let body = self.lower_single_statement(&dw.body);
                let test = self.lower_expression(&dw.test);
                out.push(oxc::Statement::DoWhileStatement(
                    oxc::DoWhileStatement::boxed(convert::convert_span(dw.span), body, test, self),
                ));
            }
            flow_ast::Statement::EmptyStatement(e) => {
                out.push(oxc::Statement::EmptyStatement(oxc::EmptyStatement::boxed(
                    convert::convert_span(e.span),
                    self,
                )));
            }
            flow_ast::Statement::ExpressionStatement(e) => {
                let expr = self.lower_expression(&e.expression);
                out.push(oxc::Statement::ExpressionStatement(
                    oxc::ExpressionStatement::boxed(convert::convert_span(e.span), expr, self),
                ));
            }
            flow_ast::Statement::ForStatement(f) => {
                let init = f.init.as_ref().map(|init| match init {
                    flow_ast::ForStatementInit::VariableDeclaration(decl) => {
                        let lowered = self.lower_variable_declaration(decl);
                        oxc::ForStatementInit::VariableDeclaration(ArenaBox::new_in(lowered, self))
                    }
                    other => match other.as_expression() {
                        Some(e) => oxc::ForStatementInit::from(self.lower_expression(e)),
                        None => oxc::ForStatementInit::from(convert::make_identifier_expr(
                            convert::convert_span(other.span()),
                            "undefined",
                            self,
                        )),
                    },
                });
                let test = f.test.as_ref().map(|e| self.lower_expression(e));
                let update = f.update.as_ref().map(|e| self.lower_expression(e));
                let body = self.lower_single_statement(&f.body);
                out.push(oxc::Statement::ForStatement(oxc::ForStatement::boxed(
                    convert::convert_span(f.span),
                    init,
                    test,
                    update,
                    body,
                    self,
                )));
            }
            flow_ast::Statement::ForInStatement(fi) => {
                let left = self.lower_for_statement_left(&fi.left);
                let right = self.lower_expression(&fi.right);
                let body = self.lower_single_statement(&fi.body);
                out.push(oxc::Statement::ForInStatement(oxc::ForInStatement::boxed(
                    convert::convert_span(fi.span),
                    left,
                    right,
                    body,
                    self,
                )));
            }
            flow_ast::Statement::ForOfStatement(fo) => {
                let left = self.lower_for_statement_left(&fo.left);
                let right = self.lower_expression(&fo.right);
                let body = self.lower_single_statement(&fo.body);
                out.push(oxc::Statement::ForOfStatement(oxc::ForOfStatement::boxed(
                    convert::convert_span(fo.span),
                    fo.r#await,
                    left,
                    right,
                    body,
                    self,
                )));
            }
            flow_ast::Statement::IfStatement(i) => {
                let test = self.lower_expression(&i.test);
                let consequent = self.lower_single_statement(&i.consequent);
                let alternate = i.alternate.as_ref().map(|a| self.lower_single_statement(a));
                out.push(oxc::Statement::IfStatement(oxc::IfStatement::boxed(
                    convert::convert_span(i.span),
                    test,
                    consequent,
                    alternate,
                    self,
                )));
            }
            flow_ast::Statement::LabeledStatement(l) => {
                let body = self.lower_single_statement(&l.body);
                out.push(oxc::Statement::LabeledStatement(
                    oxc::LabeledStatement::boxed(
                        convert::convert_span(l.span),
                        convert::convert_label_identifier(&l.label, self),
                        body,
                        self,
                    ),
                ));
            }
            flow_ast::Statement::ReturnStatement(r) => {
                let argument = r.argument.as_ref().map(|e| self.lower_expression(e));
                out.push(oxc::Statement::ReturnStatement(
                    oxc::ReturnStatement::boxed(convert::convert_span(r.span), argument, self),
                ));
            }
            flow_ast::Statement::SwitchStatement(sw) => {
                let discriminant = self.lower_expression(&sw.discriminant);
                let mut cases = ArenaVec::with_capacity_in(sw.cases.len(), self);
                for c in &sw.cases {
                    let test = c.test.as_ref().map(|e| self.lower_expression(e));
                    let consequent = self.lower_statement_list(&c.consequent);
                    cases.push(oxc::SwitchCase::new(
                        convert::convert_span(c.span),
                        test,
                        consequent,
                        self,
                    ));
                }
                out.push(oxc::Statement::SwitchStatement(
                    oxc::SwitchStatement::boxed(
                        convert::convert_span(sw.span),
                        discriminant,
                        cases,
                        self,
                    ),
                ));
            }
            flow_ast::Statement::ThrowStatement(t) => {
                let arg = self.lower_expression(&t.argument);
                out.push(oxc::Statement::ThrowStatement(oxc::ThrowStatement::boxed(
                    convert::convert_span(t.span),
                    arg,
                    self,
                )));
            }
            flow_ast::Statement::TryStatement(tr) => {
                let block = ArenaBox::new_in(self.lower_block_statement(&tr.block), self);
                let handler = tr.handler.as_deref().map(|h| {
                    let param = h.param.as_ref().map(|p| {
                        let pattern = self.lower_binding_pattern(&p.pattern);
                        oxc::CatchParameter::new(convert::convert_span(p.span), pattern, None, self)
                    });
                    let body = ArenaBox::new_in(self.lower_block_statement(&h.body), self);
                    oxc::CatchClause::boxed(convert::convert_span(h.span), param, body, self)
                });
                let finalizer = tr
                    .finalizer
                    .as_deref()
                    .map(|f| ArenaBox::new_in(self.lower_block_statement(f), self));
                out.push(oxc::Statement::TryStatement(oxc::TryStatement::boxed(
                    convert::convert_span(tr.span),
                    block,
                    handler,
                    finalizer,
                    self,
                )));
            }
            flow_ast::Statement::WhileStatement(w) => {
                let test = self.lower_expression(&w.test);
                let body = self.lower_single_statement(&w.body);
                out.push(oxc::Statement::WhileStatement(oxc::WhileStatement::boxed(
                    convert::convert_span(w.span),
                    test,
                    body,
                    self,
                )));
            }
            flow_ast::Statement::WithStatement(w) => {
                let object = self.lower_expression(&w.object);
                let body = self.lower_single_statement(&w.body);
                out.push(oxc::Statement::WithStatement(oxc::WithStatement::boxed(
                    convert::convert_span(w.span),
                    object,
                    body,
                    self,
                )));
            }
            // Lowered in Diff B4
            flow_ast::Statement::FlowMatchStatement(m) => {
                self.record_error(LoweringError::unsupported(
                    convert::convert_span(m.span),
                    "FlowMatchStatement",
                ));
            }
            // Type-only statements stripped completely.
            flow_ast::Statement::FlowDeclareModuleExports(_)
            | flow_ast::Statement::TSTypeAliasDeclaration(_)
            | flow_ast::Statement::TSInterfaceDeclaration(_)
            | flow_ast::Statement::TSExternalModuleDeclaration(_)
            | flow_ast::Statement::TSNamespaceDeclaration(_)
            | flow_ast::Statement::TSGlobalDeclaration(_)
            | flow_ast::Statement::FlowOpaqueTypeDeclaration(_)
            | flow_ast::Statement::FlowDeclareClass(_)
            | flow_ast::Statement::FlowDeclareFunction(_)
            | flow_ast::Statement::TSNamespaceExportDeclaration(_) => {}
            // Runtime declarations
            flow_ast::Statement::VariableDeclaration(decl) => {
                if !decl.declare {
                    let lowered = self.lower_variable_declaration(decl);
                    out.push(oxc::Statement::VariableDeclaration(ArenaBox::new_in(
                        lowered, self,
                    )));
                }
            }
            flow_ast::Statement::FunctionDeclaration(f) => {
                if !f.declare && f.body.is_some() {
                    let lowered = self.lower_function(f);
                    out.push(oxc::Statement::FunctionDeclaration(ArenaBox::new_in(
                        lowered, self,
                    )));
                }
            }
            flow_ast::Statement::ClassDeclaration(c) => {
                if c.declare {
                    return;
                }
                if c.r#type == flow_ast::ClassType::FlowRecordDeclaration {
                    self.record_error(LoweringError::unsupported(
                        convert::convert_span(c.span),
                        "FlowRecordDeclaration",
                    ));
                    return;
                }
                let lowered = self.lower_class(c);
                out.push(oxc::Statement::ClassDeclaration(ArenaBox::new_in(
                    lowered, self,
                )));
            }
            flow_ast::Statement::TSEnumDeclaration(en) => {
                self.lower_enum_statement_into(en, out);
            }
            flow_ast::Statement::FlowComponentDeclaration(comp) => {
                if !comp.declare && comp.body.is_some() {
                    self.record_error(LoweringError::unsupported(
                        convert::convert_span(comp.span),
                        "FlowComponentDeclaration",
                    ));
                }
            }
            flow_ast::Statement::TSImportEqualsDeclaration(ie) => {
                if ie.import_kind == flow_ast::ImportOrExportKind::Value {
                    let lowered = self.lower_import_equals_to_var(ie);
                    out.push(oxc::Statement::VariableDeclaration(ArenaBox::new_in(
                        lowered, self,
                    )));
                }
            }
            // Module declarations
            flow_ast::Statement::ImportDeclaration(imp) => {
                if let Some(lowered) = self.lower_import_declaration(imp) {
                    out.push(oxc::Statement::ImportDeclaration(ArenaBox::new_in(
                        lowered, self,
                    )));
                }
            }
            flow_ast::Statement::ExportAllDeclaration(ea) => {
                if ea.export_kind == flow_ast::ImportOrExportKind::Value
                    && !self.is_declare_prefixed(ea.span)
                {
                    let exported = ea
                        .exported
                        .as_ref()
                        .map(|n| self.lower_module_export_name(n));
                    let source = convert::convert_string_literal(&ea.source, self);
                    let with_clause = ea
                        .with_clause
                        .as_deref()
                        .map(|wc| ArenaBox::new_in(self.lower_with_clause(wc), self));
                    out.push(oxc::Statement::ExportAllDeclaration(
                        oxc::ExportAllDeclaration::boxed(
                            convert::convert_span(ea.span),
                            exported,
                            source,
                            with_clause,
                            oxc::ImportOrExportKind::Value,
                            self,
                        ),
                    ));
                }
            }
            flow_ast::Statement::ExportDefaultDeclaration(ed) => {
                self.lower_export_default_into(ed, out);
            }
            flow_ast::Statement::ExportDeclaration(ed) => {
                self.lower_export_declaration_into(ed, out);
            }
            flow_ast::Statement::ExportNamedDeclaration(en) => {
                if let Some(lowered) = self.lower_export_named_declaration(en) {
                    out.push(oxc::Statement::ExportNamedDeclaration(ArenaBox::new_in(
                        lowered, self,
                    )));
                }
            }
            flow_ast::Statement::ExportFromDeclaration(ef) => {
                if let Some(lowered) = self.lower_export_from_declaration(ef) {
                    out.push(oxc::Statement::ExportFromDeclaration(ArenaBox::new_in(
                        lowered, self,
                    )));
                }
            }
            flow_ast::Statement::TSExportAssignment(ea) => {
                let span = convert::convert_span(ea.span);
                let module_exports = oxc::AssignmentTarget::StaticMemberExpression(
                    oxc::StaticMemberExpression::boxed(
                        span,
                        convert::make_identifier_expr(span, "module", self),
                        convert::make_identifier_name(span, "exports", self),
                        false,
                        self,
                    ),
                );
                let right = self.lower_expression(&ea.expression);
                let assign =
                    oxc::Expression::AssignmentExpression(oxc::AssignmentExpression::boxed(
                        span,
                        AssignmentOperator::Assign,
                        module_exports,
                        right,
                        self,
                    ));
                out.push(oxc::Statement::ExpressionStatement(
                    oxc::ExpressionStatement::boxed(span, assign, self),
                ));
            }
        }
    }

    fn lower_for_statement_left(
        &mut self,
        left: &flow_ast::ForStatementLeft<'_>,
    ) -> oxc::ForStatementLeft<'b> {
        match left {
            flow_ast::ForStatementLeft::VariableDeclaration(decl) => {
                let lowered = self.lower_variable_declaration(decl);
                oxc::ForStatementLeft::VariableDeclaration(ArenaBox::new_in(lowered, self))
            }
            other => match other.as_assignment_target() {
                Some(t) => oxc::ForStatementLeft::from(self.lower_assignment_target(t)),
                None => oxc::ForStatementLeft::AssignmentTargetIdentifier(ArenaBox::new_in(
                    convert::make_identifier_reference(
                        convert::convert_span(other.span()),
                        "undefined",
                        self,
                    ),
                    self,
                )),
            },
        }
    }

    pub fn lower_variable_declaration(
        &mut self,
        decl: &flow_ast::VariableDeclaration<'_>,
    ) -> oxc::VariableDeclaration<'b> {
        let mut declarations = ArenaVec::with_capacity_in(decl.declarations.len(), self);
        for d in &decl.declarations {
            let id = self.lower_binding_pattern(&d.id);
            let init = d.init.as_ref().map(|e| self.lower_expression(e));
            declarations.push(oxc::VariableDeclarator::new(
                convert::convert_span(d.span),
                id,
                None,
                init,
                false,
                self,
            ));
        }
        oxc::VariableDeclaration::new(
            convert::convert_span(decl.span),
            convert::convert_variable_kind(decl.kind),
            declarations,
            false,
            self,
        )
    }

    fn lower_import_equals_to_var(
        &mut self,
        ie: &flow_ast::TSImportEqualsDeclaration<'_>,
    ) -> oxc::VariableDeclaration<'b> {
        let span = convert::convert_span(ie.span);
        let (kind, init) = match &ie.module_reference {
            flow_ast::TSModuleReference::ExternalModuleReference(ext) => {
                let mut args = ArenaVec::with_capacity_in(1, self);
                args.push(oxc::Argument::StringLiteral(ArenaBox::new_in(
                    convert::convert_string_literal(&ext.expression, self),
                    self,
                )));
                let ext_span = convert::convert_span(ext.span);
                let req = convert::make_call_expr(
                    ext_span,
                    convert::make_identifier_expr(ext_span, "require", self),
                    args,
                    self,
                );
                (oxc::VariableDeclarationKind::Const, req)
            }
            flow_ast::TSModuleReference::IdentifierReference(id) => {
                self.gen_id.add_usage(id.name.as_str());
                (
                    oxc::VariableDeclarationKind::Var,
                    oxc::Expression::Identifier(ArenaBox::new_in(
                        convert::convert_identifier_reference(id, self),
                        self,
                    )),
                )
            }
            flow_ast::TSModuleReference::QualifiedName(q) => (
                oxc::VariableDeclarationKind::Var,
                self.lower_ts_qualified_name_to_expr(q),
            ),
        };
        let mut declarations = ArenaVec::with_capacity_in(1, self);
        self.gen_id.add_usage(ie.id.name.as_str());
        let id = oxc::BindingPattern::BindingIdentifier(ArenaBox::new_in(
            convert::convert_binding_identifier(&ie.id, self),
            self,
        ));
        declarations.push(oxc::VariableDeclarator::new(
            span,
            id,
            None,
            Some(init),
            false,
            self,
        ));
        oxc::VariableDeclaration::new(span, kind, declarations, false, self)
    }

    fn lower_ts_qualified_name_to_expr(
        &mut self,
        q: &flow_ast::TSQualifiedName<'_>,
    ) -> oxc::Expression<'b> {
        let object = match &q.left {
            flow_ast::TSTypeName::IdentifierReference(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::Expression::Identifier(ArenaBox::new_in(
                    convert::convert_identifier_reference(id, self),
                    self,
                ))
            }
            flow_ast::TSTypeName::QualifiedName(inner) => {
                self.lower_ts_qualified_name_to_expr(inner)
            }
            flow_ast::TSTypeName::ThisExpression(t) => oxc::Expression::ThisExpression(
                oxc::ThisExpression::boxed(convert::convert_span(t.span), self),
            ),
        };
        oxc::Expression::StaticMemberExpression(oxc::StaticMemberExpression::boxed(
            convert::convert_span(q.span),
            object,
            convert::convert_identifier_name(&q.right, self),
            false,
            self,
        ))
    }

    fn lower_import_declaration(
        &mut self,
        imp: &flow_ast::ImportDeclaration<'_>,
    ) -> Option<oxc::ImportDeclaration<'b>> {
        if imp.import_kind != flow_ast::ImportOrExportKind::Value {
            return None;
        }
        let specifiers = match &imp.specifiers {
            None => None,
            Some(specs) => {
                let had_specs = !specs.is_empty();
                let mut kept = ArenaVec::with_capacity_in(specs.len(), self);
                for s in specs {
                    match s {
                        flow_ast::ImportDeclarationSpecifier::ImportDefaultSpecifier(d) => {
                            self.gen_id.add_usage(d.local.name.as_str());
                            kept.push(oxc::ImportDeclarationSpecifier::ImportDefaultSpecifier(
                                oxc::ImportDefaultSpecifier::boxed(
                                    convert::convert_span(d.span),
                                    convert::convert_binding_identifier(&d.local, self),
                                    self,
                                ),
                            ));
                        }
                        flow_ast::ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
                            self.gen_id.add_usage(ns.local.name.as_str());
                            kept.push(oxc::ImportDeclarationSpecifier::ImportNamespaceSpecifier(
                                oxc::ImportNamespaceSpecifier::boxed(
                                    convert::convert_span(ns.span),
                                    convert::convert_binding_identifier(&ns.local, self),
                                    self,
                                ),
                            ));
                        }
                        flow_ast::ImportDeclarationSpecifier::ImportSpecifier(sp) => {
                            if sp.import_kind != flow_ast::ImportOrExportKind::Value {
                                continue;
                            }
                            self.gen_id.add_usage(sp.local.name.as_str());
                            let imported = self.lower_module_export_name(&sp.imported);
                            kept.push(oxc::ImportDeclarationSpecifier::ImportSpecifier(
                                oxc::ImportSpecifier::boxed(
                                    convert::convert_span(sp.span),
                                    imported,
                                    convert::convert_binding_identifier(&sp.local, self),
                                    oxc::ImportOrExportKind::Value,
                                    self,
                                ),
                            ));
                        }
                    }
                }
                if had_specs && kept.is_empty() {
                    return None;
                }
                Some(kept)
            }
        };
        let source = convert::convert_string_literal(&imp.source, self);
        let with_clause = imp
            .with_clause
            .as_deref()
            .map(|wc| ArenaBox::new_in(self.lower_with_clause(wc), self));
        Some(oxc::ImportDeclaration::new(
            convert::convert_span(imp.span),
            specifiers,
            source,
            imp.phase.map(convert::convert_import_phase),
            with_clause,
            oxc::ImportOrExportKind::Value,
            self,
        ))
    }

    fn lower_export_declaration_into(
        &mut self,
        ed: &flow_ast::ExportDeclaration<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        let span = convert::convert_span(ed.span);
        let decl = match &ed.declaration {
            flow_ast::Declaration::VariableDeclaration(d) => {
                if d.declare {
                    return;
                }
                let lowered = self.lower_variable_declaration(d);
                oxc::Declaration::VariableDeclaration(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Declaration::FunctionDeclaration(f) => {
                if f.declare || f.body.is_none() {
                    return;
                }
                let lowered = self.lower_function(f);
                oxc::Declaration::FunctionDeclaration(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Declaration::ClassDeclaration(c) => {
                if c.declare {
                    return;
                }
                if c.r#type == flow_ast::ClassType::FlowRecordDeclaration {
                    self.record_error(LoweringError::unsupported(
                        convert::convert_span(c.span),
                        "FlowRecordDeclaration",
                    ));
                    return;
                }
                let lowered = self.lower_class(c);
                oxc::Declaration::ClassDeclaration(ArenaBox::new_in(lowered, self))
            }
            flow_ast::Declaration::TSEnumDeclaration(en) => {
                if en.declare {
                    return;
                }
                self.lower_enum_declaration(en)
            }
            flow_ast::Declaration::FlowComponentDeclaration(comp) => {
                if !comp.declare && comp.body.is_some() {
                    self.record_error(LoweringError::unsupported(
                        convert::convert_span(comp.span),
                        "FlowComponentDeclaration",
                    ));
                }
                return;
            }
            flow_ast::Declaration::TSImportEqualsDeclaration(ie) => {
                if ie.import_kind != flow_ast::ImportOrExportKind::Value {
                    return;
                }
                let lowered = self.lower_import_equals_to_var(ie);
                oxc::Declaration::VariableDeclaration(ArenaBox::new_in(lowered, self))
            }
            // All type-only exported declarations are stripped.
            flow_ast::Declaration::TSTypeAliasDeclaration(_)
            | flow_ast::Declaration::TSInterfaceDeclaration(_)
            | flow_ast::Declaration::TSExternalModuleDeclaration(_)
            | flow_ast::Declaration::TSNamespaceDeclaration(_)
            | flow_ast::Declaration::TSGlobalDeclaration(_)
            | flow_ast::Declaration::FlowOpaqueTypeDeclaration(_)
            | flow_ast::Declaration::FlowDeclareClass(_)
            | flow_ast::Declaration::FlowDeclareFunction(_) => return,
        };
        out.push(oxc::Statement::ExportDeclaration(
            oxc::ExportDeclaration::boxed(span, decl, self),
        ));
    }

    fn is_declare_prefixed(&self, span: flow_oxc_span::Span) -> bool {
        let Some(slice) = self.source_text.get(span.start as usize..span.end as usize) else {
            return false;
        };
        let Some(rest) = slice.strip_prefix("declare") else {
            return false;
        };
        rest.chars()
            .next()
            .is_none_or(|c| !(c.is_alphanumeric() || c == '_' || c == '$'))
    }

    fn lower_export_named_declaration(
        &mut self,
        en: &flow_ast::ExportNamedDeclaration<'_>,
    ) -> Option<oxc::ExportNamedDeclaration<'b>> {
        if en.export_kind != flow_ast::ImportOrExportKind::Value
            || self.is_declare_prefixed(en.span)
        {
            return None;
        }
        let specifiers = self.lower_export_specifiers(&en.specifiers)?;
        Some(oxc::ExportNamedDeclaration::new(
            convert::convert_span(en.span),
            specifiers,
            oxc::ImportOrExportKind::Value,
            self,
        ))
    }

    fn lower_export_from_declaration(
        &mut self,
        ef: &flow_ast::ExportFromDeclaration<'_>,
    ) -> Option<oxc::ExportFromDeclaration<'b>> {
        if ef.export_kind != flow_ast::ImportOrExportKind::Value
            || self.is_declare_prefixed(ef.span)
        {
            return None;
        }
        let specifiers = self.lower_export_specifiers(&ef.specifiers)?;
        let source = convert::convert_string_literal(&ef.source, self);
        let with_clause = ef
            .with_clause
            .as_deref()
            .map(|wc| ArenaBox::new_in(self.lower_with_clause(wc), self));
        Some(oxc::ExportFromDeclaration::new(
            convert::convert_span(ef.span),
            specifiers,
            source,
            oxc::ImportOrExportKind::Value,
            with_clause,
            self,
        ))
    }

    fn lower_export_specifiers(
        &mut self,
        specs: &[flow_ast::ExportSpecifier<'_>],
    ) -> Option<ArenaVec<'b, oxc::ExportSpecifier<'b>>> {
        let had_specs = !specs.is_empty();
        let mut kept = ArenaVec::with_capacity_in(specs.len(), self);
        for s in specs {
            if s.export_kind != flow_ast::ImportOrExportKind::Value {
                continue;
            }
            let local = self.lower_module_export_name(&s.local);
            let exported = self.lower_module_export_name(&s.exported);
            kept.push(oxc::ExportSpecifier::new(
                convert::convert_span(s.span),
                local,
                exported,
                oxc::ImportOrExportKind::Value,
                self,
            ));
        }
        if had_specs && kept.is_empty() {
            return None;
        }
        Some(kept)
    }

    fn lower_export_default_into(
        &mut self,
        ed: &flow_ast::ExportDefaultDeclaration<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        let span = convert::convert_span(ed.span);
        let declaration = match &ed.declaration {
            flow_ast::ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                if f.declare || f.body.is_none() {
                    return;
                }
                let lowered = self.lower_function(f);
                oxc::ExportDefaultDeclarationKind::FunctionDeclaration(ArenaBox::new_in(
                    lowered, self,
                ))
            }
            flow_ast::ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                if c.declare {
                    return;
                }
                if c.r#type == flow_ast::ClassType::FlowRecordDeclaration {
                    self.record_error(LoweringError::unsupported(
                        convert::convert_span(c.span),
                        "FlowRecordDeclaration",
                    ));
                    return;
                }
                let lowered = self.lower_class(c);
                oxc::ExportDefaultDeclarationKind::ClassDeclaration(ArenaBox::new_in(lowered, self))
            }
            flow_ast::ExportDefaultDeclarationKind::TSEnumDeclaration(en) => {
                self.lower_export_default_enum_into(span, en, out);
                return;
            }
            flow_ast::ExportDefaultDeclarationKind::FlowComponentDeclaration(comp) => {
                if !comp.declare && comp.body.is_some() {
                    self.record_error(LoweringError::unsupported(
                        convert::convert_span(comp.span),
                        "FlowComponentDeclaration",
                    ));
                }
                return;
            }
            // Ambient / type-only default exports are stripped.
            flow_ast::ExportDefaultDeclarationKind::TSInterfaceDeclaration(_)
            | flow_ast::ExportDefaultDeclarationKind::FlowDeclareClass(_)
            | flow_ast::ExportDefaultDeclarationKind::FlowDeclareFunction(_)
            | flow_ast::ExportDefaultDeclarationKind::FlowDeclareDefaultType(_) => return,
            other => match other.as_expression() {
                Some(e) => oxc::ExportDefaultDeclarationKind::from(self.lower_expression(e)),
                None => return,
            },
        };
        out.push(oxc::Statement::ExportDefaultDeclaration(
            oxc::ExportDefaultDeclaration::boxed(span, declaration, self),
        ));
    }

    fn lower_module_export_name(
        &mut self,
        name: &flow_ast::ModuleExportName<'_>,
    ) -> oxc::ModuleExportName<'b> {
        match name {
            flow_ast::ModuleExportName::IdentifierName(id) => {
                oxc::ModuleExportName::IdentifierName(convert::convert_identifier_name(id, self))
            }
            flow_ast::ModuleExportName::IdentifierReference(id) => {
                self.gen_id.add_usage(id.name.as_str());
                oxc::ModuleExportName::IdentifierReference(convert::convert_identifier_reference(
                    id, self,
                ))
            }
            flow_ast::ModuleExportName::StringLiteral(s) => {
                oxc::ModuleExportName::StringLiteral(convert::convert_string_literal(s, self))
            }
        }
    }

    fn lower_with_clause(&mut self, wc: &flow_ast::WithClause<'_>) -> oxc::WithClause<'b> {
        let mut with_entries = ArenaVec::with_capacity_in(wc.with_entries.len(), self);
        for e in &wc.with_entries {
            let key = match &e.key {
                flow_ast::ImportAttributeKey::Identifier(id) => {
                    oxc::ImportAttributeKey::Identifier(convert::convert_identifier_name(id, self))
                }
                flow_ast::ImportAttributeKey::StringLiteral(s) => {
                    oxc::ImportAttributeKey::StringLiteral(convert::convert_string_literal(s, self))
                }
            };
            let value = convert::convert_string_literal(&e.value, self);
            with_entries.push(oxc::ImportAttribute::new(
                convert::convert_span(e.span),
                key,
                value,
                self,
            ));
        }
        let keyword = match wc.keyword {
            flow_ast::WithClauseKeyword::With => oxc::WithClauseKeyword::With,
            flow_ast::WithClauseKeyword::Assert => oxc::WithClauseKeyword::Assert,
        };
        oxc::WithClause::new(convert::convert_span(wc.span), keyword, with_entries, self)
    }

    pub(crate) fn make_const_decl(
        &self,
        span: Span,
        id: oxc::BindingPattern<'b>,
        init: oxc::Expression<'b>,
    ) -> oxc::VariableDeclaration<'b> {
        let mut declarations = ArenaVec::with_capacity_in(1, self);
        declarations.push(oxc::VariableDeclarator::new(
            span,
            id,
            None,
            Some(init),
            false,
            self,
        ));
        oxc::VariableDeclaration::new(
            span,
            oxc::VariableDeclarationKind::Const,
            declarations,
            false,
            self,
        )
    }
}
