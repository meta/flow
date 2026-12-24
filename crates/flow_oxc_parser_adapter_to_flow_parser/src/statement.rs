/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Conversion of statements, declarations, and module declarations from
//! `flow_oxc_ast` into `flow_parser::ast::statement`.

use std::sync::Arc;

use dupe::Dupe;
use flow_oxc_ast::ast as oxc;
use flow_oxc_span::GetSpan;
use flow_oxc_span::Span;
use flow_oxc_syntax::operator::UnaryOperator;
use flow_parser::ast;
use flow_parser::ast::statement as stmt;
use flow_parser::ast::types;
use flow_parser::loc::Loc;

use crate::Converter;
use crate::expression::convert_import_phase;
use crate::literal;
use crate::matching::convert_variable_kind;

impl<'a> Converter<'a> {
    pub fn convert_function_body(
        &self,
        body: &oxc::FunctionBody<'_>,
    ) -> (Loc, stmt::Block<Loc, Loc>) {
        self.without_ambient(|| {
            let mut stmts = Vec::with_capacity(body.directives.len() + body.statements.len());
            for dir in &body.directives {
                stmts.push(literal::convert_directive(
                    &self.spans,
                    dir,
                    self.module_ref_prefix.as_deref(),
                ));
            }
            for s in &body.statements {
                stmts.push(self.convert_statement(s));
            }
            (
                self.spans.loc(body.span),
                stmt::Block {
                    body: Arc::from(stmts),
                    comments: None,
                },
            )
        })
    }

    pub fn convert_block_statement(
        &self,
        block: &oxc::BlockStatement<'_>,
    ) -> (Loc, stmt::Block<Loc, Loc>) {
        (
            self.spans.loc(block.span),
            stmt::Block {
                body: block
                    .body
                    .iter()
                    .map(|s| self.convert_statement(s))
                    .collect(),
                comments: None,
            },
        )
    }

    pub fn convert_statement(&self, s: &oxc::Statement<'_>) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(s.span());
        let inner = match s {
            oxc::Statement::BlockStatement(b) => stmt::StatementInner::Block {
                loc,
                inner: Arc::new(stmt::Block {
                    body: b.body.iter().map(|st| self.convert_statement(st)).collect(),
                    comments: None,
                }),
            },
            oxc::Statement::BreakStatement(b) => stmt::StatementInner::Break {
                loc,
                inner: Arc::new(stmt::Break {
                    label: b
                        .label
                        .as_ref()
                        .map(|l| literal::convert_label_identifier(&self.spans, l)),
                    comments: None,
                }),
            },
            oxc::Statement::ContinueStatement(c) => stmt::StatementInner::Continue {
                loc,
                inner: Arc::new(stmt::Continue {
                    label: c
                        .label
                        .as_ref()
                        .map(|l| literal::convert_label_identifier(&self.spans, l)),
                    comments: None,
                }),
            },
            oxc::Statement::DebuggerStatement(_) => stmt::StatementInner::Debugger {
                loc,
                inner: Arc::new(stmt::Debugger { comments: None }),
            },
            oxc::Statement::DoWhileStatement(dw) => stmt::StatementInner::DoWhile {
                loc,
                inner: Arc::new(stmt::DoWhile {
                    body: self.convert_statement(&dw.body),
                    test: self.convert_expression(&dw.test),
                    comments: None,
                }),
            },
            oxc::Statement::EmptyStatement(_) => stmt::StatementInner::Empty {
                loc,
                inner: Arc::new(stmt::Empty { comments: None }),
            },
            oxc::Statement::ExpressionStatement(es) => stmt::StatementInner::Expression {
                loc,
                inner: Arc::new(stmt::Expression {
                    expression: self.convert_expression(&es.expression),
                    directive: None,
                    comments: self.comments_for(es.span),
                }),
            },
            oxc::Statement::ForStatement(f) => stmt::StatementInner::For {
                loc,
                inner: Arc::new(stmt::For {
                    init: f.init.as_ref().map(|init| match init {
                        oxc::ForStatementInit::VariableDeclaration(decl) => {
                            stmt::for_::Init::InitDeclaration((
                                self.spans.loc(decl.span),
                                self.convert_variable_declaration_inner(decl),
                            ))
                        }
                        other => match other.as_expression() {
                            Some(e) => stmt::for_::Init::InitExpression(self.convert_expression(e)),
                            None => stmt::for_::Init::InitExpression(
                                literal::make_null_literal_expr(self.spans.loc(other.span())),
                            ),
                        },
                    }),
                    test: f.test.as_ref().map(|e| self.convert_expression(e)),
                    update: f.update.as_ref().map(|e| self.convert_expression(e)),
                    body: self.convert_statement(&f.body),
                    comments: None,
                }),
            },
            oxc::Statement::ForInStatement(fi) => stmt::StatementInner::ForIn {
                loc,
                inner: Arc::new(stmt::ForIn {
                    left: match &fi.left {
                        oxc::ForStatementLeft::VariableDeclaration(decl) => {
                            stmt::for_in::Left::LeftDeclaration((
                                self.spans.loc(decl.span),
                                self.convert_variable_declaration_inner(decl),
                            ))
                        }
                        other => stmt::for_in::Left::LeftPattern(
                            self.convert_for_statement_left_pattern(other),
                        ),
                    },
                    right: self.convert_expression(&fi.right),
                    body: self.convert_statement(&fi.body),
                    comments: None,
                }),
            },
            oxc::Statement::ForOfStatement(fo) => stmt::StatementInner::ForOf {
                loc,
                inner: Arc::new(stmt::ForOf {
                    left: match &fo.left {
                        oxc::ForStatementLeft::VariableDeclaration(decl) => {
                            stmt::for_of::Left::LeftDeclaration((
                                self.spans.loc(decl.span),
                                self.convert_variable_declaration_inner(decl),
                            ))
                        }
                        other => stmt::for_of::Left::LeftPattern(
                            self.convert_for_statement_left_pattern(other),
                        ),
                    },
                    right: self.convert_expression(&fo.right),
                    body: self.convert_statement(&fo.body),
                    await_: fo.r#await,
                    comments: None,
                }),
            },
            oxc::Statement::IfStatement(if_s) => stmt::StatementInner::If {
                loc,
                inner: Arc::new(stmt::If {
                    test: self.convert_expression(&if_s.test),
                    consequent: self.convert_statement(&if_s.consequent),
                    alternate: if_s.alternate.as_ref().map(|alt| stmt::if_::Alternate {
                        loc: self.spans.loc(alt.span()),
                        body: self.convert_statement(alt),
                        comments: None,
                    }),
                    comments: None,
                }),
            },
            oxc::Statement::LabeledStatement(lab) => stmt::StatementInner::Labeled {
                loc,
                inner: Arc::new(stmt::Labeled {
                    label: literal::convert_label_identifier(&self.spans, &lab.label),
                    body: self.convert_statement(&lab.body),
                    comments: None,
                }),
            },
            oxc::Statement::ReturnStatement(ret) => stmt::StatementInner::Return {
                loc: loc.dupe(),
                inner: Arc::new(stmt::Return {
                    argument: ret.argument.as_ref().map(|e| self.convert_expression(e)),
                    comments: None,
                    return_out: loc,
                }),
            },
            oxc::Statement::SwitchStatement(sw) => {
                let discriminant = self.convert_expression(&sw.discriminant);
                let exhaustive_out = discriminant.loc().dupe();
                stmt::StatementInner::Switch {
                    loc,
                    inner: Arc::new(stmt::Switch {
                        discriminant,
                        cases: sw
                            .cases
                            .iter()
                            .map(|c| {
                                let test = c.test.as_ref().map(|e| self.convert_expression(e));
                                let case_test_loc = c.test.as_ref().map(|e| {
                                    self.spans.loc(Span::new(
                                        c.span.start,
                                        e.span().end.max(c.span.start),
                                    ))
                                });
                                stmt::switch::Case {
                                    loc: self.spans.loc(c.span),
                                    test,
                                    case_test_loc,
                                    consequent: c
                                        .consequent
                                        .iter()
                                        .map(|st| self.convert_statement(st))
                                        .collect(),
                                    comments: None,
                                }
                            })
                            .collect(),
                        comments: None,
                        exhaustive_out,
                    }),
                }
            }
            oxc::Statement::ThrowStatement(th) => stmt::StatementInner::Throw {
                loc,
                inner: Arc::new(stmt::Throw {
                    argument: self.convert_expression(&th.argument),
                    comments: None,
                }),
            },
            oxc::Statement::TryStatement(tr) => stmt::StatementInner::Try {
                loc,
                inner: Arc::new(stmt::Try {
                    block: self.convert_block_statement(&tr.block),
                    handler: tr.handler.as_deref().map(|h| stmt::try_::CatchClause {
                        loc: self.spans.loc(h.span),
                        param: h.param.as_ref().map(|p| {
                            self.convert_binding_pattern(
                                &p.pattern,
                                p.type_annotation.as_deref(),
                                false,
                            )
                        }),
                        body: self.convert_block_statement(&h.body),
                        comments: None,
                    }),
                    finalizer: tr
                        .finalizer
                        .as_deref()
                        .map(|f| self.convert_block_statement(f)),
                    comments: None,
                }),
            },
            oxc::Statement::WhileStatement(w) => stmt::StatementInner::While {
                loc,
                inner: Arc::new(stmt::While {
                    test: self.convert_expression(&w.test),
                    body: self.convert_statement(&w.body),
                    comments: None,
                }),
            },
            oxc::Statement::WithStatement(w) => stmt::StatementInner::With {
                loc,
                inner: Arc::new(stmt::With {
                    object: self.convert_expression(&w.object),
                    body: self.convert_statement(&w.body),
                    comments: None,
                }),
            },
            oxc::Statement::FlowMatchStatement(m) => {
                return self.convert_flow_match_statement(m);
            }
            oxc::Statement::FlowDeclareModuleExports(dme) => {
                stmt::StatementInner::DeclareModuleExports {
                    loc,
                    inner: Arc::new(stmt::DeclareModuleExports {
                        annot: self.convert_type_annotation(&dme.type_annotation),
                        comments: None,
                    }),
                }
            }
            // Declarations
            oxc::Statement::VariableDeclaration(decl) => {
                return self.convert_variable_declaration(decl);
            }
            oxc::Statement::FunctionDeclaration(f) => {
                return self.convert_function_declaration(f);
            }
            oxc::Statement::ClassDeclaration(c) => {
                return self.convert_class_declaration(c);
            }
            oxc::Statement::TSTypeAliasDeclaration(ta) => {
                return self.convert_type_alias_declaration(ta);
            }
            oxc::Statement::TSInterfaceDeclaration(iface) => {
                return self.convert_interface_declaration(iface);
            }
            oxc::Statement::TSEnumDeclaration(en) => {
                return self.convert_enum_declaration(en);
            }
            oxc::Statement::TSExternalModuleDeclaration(m) => {
                return self.convert_external_module_declaration(m);
            }
            oxc::Statement::TSNamespaceDeclaration(ns) => {
                return self.convert_namespace_declaration(ns);
            }
            oxc::Statement::TSGlobalDeclaration(g) => {
                return self.convert_global_declaration(g);
            }
            oxc::Statement::TSImportEqualsDeclaration(ie) => {
                return self.convert_import_equals_declaration(ie, false);
            }
            oxc::Statement::FlowOpaqueTypeDeclaration(op) => {
                return self.convert_opaque_type_declaration(op);
            }
            oxc::Statement::FlowDeclareClass(dc) => {
                return self.convert_flow_declare_class(dc);
            }
            oxc::Statement::FlowDeclareFunction(df) => {
                return self.convert_flow_declare_function(df);
            }
            oxc::Statement::FlowComponentDeclaration(comp) => {
                return self.convert_flow_component_declaration(comp);
            }
            // Module declarations
            oxc::Statement::ImportDeclaration(imp) => {
                return self.convert_import_declaration(imp);
            }
            oxc::Statement::ExportAllDeclaration(ea) => {
                return self.convert_export_all_declaration(ea);
            }
            oxc::Statement::ExportDefaultDeclaration(ed) => {
                return self.convert_export_default_declaration(ed);
            }
            oxc::Statement::ExportDeclaration(ed) => {
                return self.convert_export_declaration(ed);
            }
            oxc::Statement::ExportNamedDeclaration(en) => {
                return self.convert_export_named_declaration(en);
            }
            oxc::Statement::ExportFromDeclaration(ef) => {
                return self.convert_export_from_declaration(ef);
            }
            oxc::Statement::TSExportAssignment(ea) => stmt::StatementInner::ExportAssignment {
                loc,
                inner: Arc::new(stmt::ExportAssignment {
                    rhs: stmt::ExportAssignmentRhs::Expression(
                        self.convert_expression(&ea.expression),
                    ),
                    comments: None,
                }),
            },
            oxc::Statement::TSNamespaceExportDeclaration(ne) => {
                stmt::StatementInner::NamespaceExportDeclaration {
                    loc,
                    inner: Arc::new(stmt::NamespaceExportDeclaration {
                        id: literal::convert_identifier_name(&self.spans, &ne.id),
                        comments: None,
                    }),
                }
            }
        };
        stmt::Statement::new(inner)
    }

    fn convert_for_statement_left_pattern(
        &self,
        left: &oxc::ForStatementLeft<'_>,
    ) -> ast::pattern::Pattern<Loc, Loc> {
        match left.as_assignment_target() {
            Some(target) => self.convert_assignment_target(target),
            None => {
                let loc = self.spans.loc(left.span());
                ast::pattern::Pattern::Expression {
                    loc: loc.dupe(),
                    inner: Arc::new(literal::make_null_literal_expr(loc)),
                }
            }
        }
    }

    pub fn convert_declaration(&self, decl: &oxc::Declaration<'_>) -> stmt::Statement<Loc, Loc> {
        match decl {
            oxc::Declaration::VariableDeclaration(d) => self.convert_variable_declaration(d),
            oxc::Declaration::FunctionDeclaration(f) => self.convert_function_declaration(f),
            oxc::Declaration::ClassDeclaration(c) => self.convert_class_declaration(c),
            oxc::Declaration::TSTypeAliasDeclaration(ta) => self.convert_type_alias_declaration(ta),
            oxc::Declaration::TSInterfaceDeclaration(i) => self.convert_interface_declaration(i),
            oxc::Declaration::TSEnumDeclaration(e) => self.convert_enum_declaration(e),
            oxc::Declaration::TSExternalModuleDeclaration(m) => {
                self.convert_external_module_declaration(m)
            }
            oxc::Declaration::TSNamespaceDeclaration(ns) => self.convert_namespace_declaration(ns),
            oxc::Declaration::TSGlobalDeclaration(g) => self.convert_global_declaration(g),
            oxc::Declaration::TSImportEqualsDeclaration(ie) => {
                self.convert_import_equals_declaration(ie, false)
            }
            oxc::Declaration::FlowOpaqueTypeDeclaration(op) => {
                self.convert_opaque_type_declaration(op)
            }
            oxc::Declaration::FlowDeclareClass(dc) => self.convert_flow_declare_class(dc),
            oxc::Declaration::FlowDeclareFunction(df) => self.convert_flow_declare_function(df),
            oxc::Declaration::FlowComponentDeclaration(c) => {
                self.convert_flow_component_declaration(c)
            }
        }
    }

    fn convert_variable_declaration_inner(
        &self,
        decl: &oxc::VariableDeclaration<'_>,
    ) -> stmt::VariableDeclaration<Loc, Loc> {
        stmt::VariableDeclaration {
            declarations: decl
                .declarations
                .iter()
                .map(|d| stmt::variable::Declarator {
                    loc: self.spans.loc(d.span),
                    id: self.convert_binding_pattern(&d.id, d.type_annotation.as_deref(), false),
                    init: d.init.as_ref().map(|e| self.convert_expression(e)),
                    definite: d.definite,
                })
                .collect(),
            kind: convert_variable_kind(decl.kind),
            comments: self.comments_for(decl.span),
        }
    }

    fn convert_variable_declaration(
        &self,
        decl: &oxc::VariableDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(decl.span);
        let var_decl = self.convert_variable_declaration_inner(decl);
        let is_implicit_ambient =
            self.is_ambient() && decl.declarations.iter().all(|d| d.init.is_none());
        if decl.declare || is_implicit_ambient {
            stmt::Statement::new(stmt::StatementInner::DeclareVariable {
                loc,
                inner: Arc::new(stmt::DeclareVariable {
                    declarations: var_decl.declarations,
                    kind: var_decl.kind,
                    comments: var_decl.comments,
                }),
            })
        } else {
            stmt::Statement::new(stmt::StatementInner::VariableDeclaration {
                loc,
                inner: Arc::new(var_decl),
            })
        }
    }

    fn convert_function_declaration(&self, f: &oxc::Function<'_>) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(f.span);
        if f.declare || f.body.is_none() {
            let fn_ty = self.function_to_type(f);
            let fn_start = f
                .type_parameters
                .as_deref()
                .map_or(f.params.span.start, |tp| tp.span.start);
            let fn_end = crate::span::trim_trailing_semicolon(self.spans.source_text(), f.span)
                .end
                .max(fn_start);
            let fn_loc = self.spans.loc(Span::new(fn_start, fn_end));
            return stmt::Statement::new(stmt::StatementInner::DeclareFunction {
                loc,
                inner: Arc::new(stmt::DeclareFunction {
                    id: f
                        .id
                        .as_ref()
                        .map(|id| literal::convert_binding_identifier(&self.spans, id)),
                    annot: types::Annotation {
                        loc: fn_loc.dupe(),
                        annotation: types::Type::new(types::TypeInner::Function {
                            loc: fn_loc,
                            inner: Arc::new(fn_ty),
                        }),
                    },
                    predicate: None,
                    comments: self.comments_for(f.span),
                    implicit_declare: !f.declare,
                }),
            });
        }
        stmt::Statement::new(stmt::StatementInner::FunctionDeclaration {
            loc,
            inner: Arc::new(self.convert_function(f)),
        })
    }

    fn convert_class_declaration(&self, c: &oxc::Class<'_>) -> stmt::Statement<Loc, Loc> {
        if c.r#type == oxc::ClassType::FlowRecordDeclaration {
            return self.convert_record_declaration(c);
        }
        let loc = self.spans.loc(c.span);
        if (c.declare || (!self.is_flow && self.is_ambient() && c.decorators.is_empty()))
            && let Some(id) = &c.id
        {
            return self.convert_ambient_class_declaration(c, id);
        }
        stmt::Statement::new(stmt::StatementInner::ClassDeclaration {
            loc,
            inner: Arc::new(self.convert_class(c)),
        })
    }

    fn convert_record_declaration(&self, c: &oxc::Class<'_>) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(c.span);
        let id = c.id.as_ref().map_or_else(
            || literal::make_identifier(self.spans.point_loc(c.span.start), ""),
            |id| literal::convert_binding_identifier(&self.spans, id),
        );
        let tparams = c
            .type_parameters
            .as_deref()
            .map(|tp| self.convert_type_params(tp));
        let after_header = c
            .type_parameters
            .as_deref()
            .map(|tp| tp.span.end)
            .or_else(|| c.id.as_ref().map(|id| id.span.end))
            .unwrap_or(c.span.start);
        let implements = self.convert_class_implements(&c.implements, after_header);
        let before_body = c
            .heritage
            .as_ref()
            .map(|h| h.expression.span().start)
            .or_else(|| c.implements.first().map(|imp| imp.span.start))
            .unwrap_or(c.body.span.start);
        let invalid_syntax =
            crate::span::find_token_byte(self.spans.source_text(), after_header, before_body, b'=')
                .map(|eq_pos| stmt::record_declaration::InvalidSyntax {
                    invalid_infix_equals: Some(self.spans.loc(Span::sized(eq_pos, 1))),
                });

        let elements: Arc<[_]> = c
            .body
            .body
            .iter()
            .filter_map(|el| match el {
                oxc::ClassElement::PropertyDefinition(p) => {
                    let prop_loc = self.spans.loc(p.span);
                    let key = self.convert_object_property_key_with_leading(&p.key, p.span.start);
                    let annot = p.type_annotation.as_deref().map_or_else(
                        || types::Annotation {
                            loc: prop_loc.dupe(),
                            annotation: types::Type::new(types::TypeInner::Any {
                                loc: prop_loc.dupe(),
                                comments: None,
                            }),
                        },
                        |a| self.convert_type_annotation(a),
                    );
                    let invalid_variance =
                        self.make_variance(p.span.start, p.readonly, p.writeonly);
                    let invalid_optional = if p.optional {
                        let annot_start = p
                            .type_annotation
                            .as_deref()
                            .map_or(p.span.end, |a| a.span.start);
                        crate::span::find_token_byte(
                            self.spans.source_text(),
                            p.key.span().end,
                            annot_start,
                            b'?',
                        )
                        .map(|pos| self.spans.loc(Span::sized(pos, 1)))
                    } else {
                        None
                    };
                    let invalid_suffix_semicolon =
                        if self.spans.slice(p.span).ends_with(';') && p.span.end > p.span.start {
                            Some(self.spans.loc(Span::sized(p.span.end - 1, 1)))
                        } else {
                            None
                        };
                    let prop_invalid_syntax = if invalid_variance.is_some()
                        || invalid_optional.is_some()
                        || invalid_suffix_semicolon.is_some()
                    {
                        Some(stmt::record_declaration::InvalidPropertySyntax {
                            invalid_variance,
                            invalid_optional,
                            invalid_suffix_semicolon,
                        })
                    } else {
                        None
                    };
                    let comments = self.leading_comments_for(p.span.start);
                    if p.r#static {
                        let value = p.value.as_ref().map_or_else(
                            || literal::make_null_literal_expr(prop_loc.dupe()),
                            |e| self.convert_expression(e),
                        );
                        Some(stmt::record_declaration::BodyElement::StaticProperty(
                            stmt::record_declaration::StaticProperty {
                                loc: prop_loc,
                                key,
                                annot,
                                value,
                                comments,
                                invalid_syntax: prop_invalid_syntax,
                            },
                        ))
                    } else {
                        let default_value = p.value.as_ref().map(|e| self.convert_expression(e));
                        Some(stmt::record_declaration::BodyElement::Property(
                            stmt::record_declaration::Property {
                                loc: prop_loc,
                                key,
                                annot,
                                default_value,
                                comments,
                                invalid_syntax: prop_invalid_syntax,
                            },
                        ))
                    }
                }
                oxc::ClassElement::MethodDefinition(m) => {
                    let meth_loc = self.spans.loc(m.span);
                    let key = self.convert_object_property_key_with_leading(&m.key, m.span.start);
                    Some(stmt::record_declaration::BodyElement::Method(
                        ast::class::Method {
                            loc: meth_loc,
                            kind: ast::class::MethodKind::Method,
                            key,
                            value: (
                                self.spans.loc(m.value.span),
                                self.convert_function(&m.value),
                            ),
                            static_: m.r#static,
                            override_: false,
                            ts_accessibility: None,
                            decorators: Arc::from([]),
                            comments: self.comments_for(m.span),
                        },
                    ))
                }
                _ => None,
            })
            .collect();

        let body = stmt::record_declaration::Body {
            loc: self.spans.loc(c.body.span),
            body: elements,
            comments: None,
        };
        stmt::Statement::new(stmt::StatementInner::RecordDeclaration {
            loc,
            inner: Arc::new(stmt::RecordDeclaration {
                id,
                tparams,
                implements,
                body,
                comments: self.comments_for(c.span),
                invalid_syntax,
            }),
        })
    }

    fn convert_ambient_class_declaration(
        &self,
        c: &oxc::Class<'_>,
        id: &oxc::BindingIdentifier<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(c.span);
        let extends = c.heritage.as_ref().and_then(|h| {
            self.expr_to_declare_class_extends(&h.expression, h.type_arguments.as_deref())
        });
        let properties: Arc<[_]> = c
            .body
            .body
            .iter()
            .filter_map(|el| self.convert_ambient_class_element(el))
            .collect();
        let separator = c.body.body.iter().find_map(|el| {
            let slice = self.spans.slice(el.span()).trim_end();
            if slice.ends_with(',') {
                Some(types::object::Separator::Comma)
            } else if slice.ends_with(';') {
                Some(types::object::Separator::Semicolon)
            } else {
                None
            }
        });
        stmt::Statement::new(stmt::StatementInner::DeclareClass {
            loc,
            inner: Arc::new(stmt::DeclareClass {
                id: literal::convert_binding_identifier(&self.spans, id),
                tparams: c
                    .type_parameters
                    .as_deref()
                    .map(|tp| self.convert_type_params(tp)),
                body: (
                    self.spans.loc(c.body.span),
                    types::Object {
                        exact: false,
                        inexact: false,
                        properties,
                        separator,
                        comments: None,
                    },
                ),
                extends,
                mixins: Arc::from([]),
                implements: self.convert_class_implements(
                    &c.implements,
                    c.heritage
                        .as_ref()
                        .map(|h| {
                            h.type_arguments
                                .as_deref()
                                .map_or(h.expression.span().end, |a| a.span.end)
                        })
                        .or_else(|| c.type_parameters.as_deref().map(|tp| tp.span.end))
                        .or_else(|| c.id.as_ref().map(|id| id.span.end))
                        .unwrap_or(c.span.start),
                ),
                abstract_: c.r#abstract,
                comments: self.comments_for(c.span),
            }),
        })
    }

    fn expr_to_declare_class_extends(
        &self,
        expr: &oxc::Expression<'_>,
        targs: Option<&oxc::TSTypeParameterInstantiation<'_>>,
    ) -> Option<(Loc, stmt::DeclareClassExtends<Loc, Loc>)> {
        match expr {
            oxc::Expression::ParenthesizedExpression(paren) => {
                self.expr_to_declare_class_extends(&paren.expression, targs)
            }
            oxc::Expression::CallExpression(call) => {
                if targs.is_some() || call.arguments.len() != 1 {
                    return None;
                }
                let (callee_loc, callee_gen) = match self
                    .expr_to_declare_class_extends(&call.callee, call.type_arguments.as_deref())?
                {
                    (loc, stmt::DeclareClassExtends::ExtendsIdent(generic)) => (loc, generic),
                    _ => return None,
                };
                let first_arg = call.arguments.first()?.as_expression()?;
                let arg = self.expr_to_declare_class_extends(first_arg, None)?;
                Some((
                    self.spans.loc(call.span),
                    stmt::DeclareClassExtends::ExtendsCall {
                        callee: (callee_loc, callee_gen),
                        arg: Box::new(arg),
                    },
                ))
            }
            oxc::Expression::TSInstantiationExpression(inst) => {
                if targs.is_some() {
                    return None;
                }
                self.expr_to_declare_class_extends(&inst.expression, Some(&inst.type_arguments))
            }
            _ => {
                let generic_id = self.expr_to_generic_id(expr)?;
                let start = expr.span().start;
                let end = targs.map_or(expr.span().end, |a| a.span.end);
                Some((
                    self.spans.loc(Span::new(start, end)),
                    stmt::DeclareClassExtends::ExtendsIdent(types::Generic {
                        id: generic_id,
                        targs: targs.map(|a| self.convert_type_args(a)),
                        comments: None,
                    }),
                ))
            }
        }
    }

    fn expr_to_generic_id(
        &self,
        expr: &oxc::Expression<'_>,
    ) -> Option<types::generic::Identifier<Loc, Loc>> {
        match expr {
            oxc::Expression::Identifier(id) => Some(types::generic::Identifier::Unqualified(
                literal::convert_identifier_reference(&self.spans, id),
            )),
            oxc::Expression::StaticMemberExpression(m) => {
                let qualification = self.expr_to_generic_id(&m.object)?;
                Some(types::generic::Identifier::Qualified(Arc::new(
                    types::generic::Qualified {
                        loc: self.spans.loc(m.span),
                        qualification,
                        id: literal::convert_identifier_name(&self.spans, &m.property),
                    },
                )))
            }
            _ => None,
        }
    }

    fn convert_ambient_class_element(
        &self,
        el: &oxc::ClassElement<'_>,
    ) -> Option<types::object::Property<Loc, Loc>> {
        match el {
            oxc::ClassElement::MethodDefinition(m) => {
                let loc = self.spans.loc(crate::span::trim_trailing_semicolon(
                    self.spans.source_text(),
                    m.span,
                ));
                let fn_loc = loc.dupe();
                let fn_ty = self.function_to_type(&m.value);
                let (value, is_method) = match m.kind {
                    oxc::MethodDefinitionKind::Get => {
                        (types::object::PropertyValue::Get(fn_loc, fn_ty), false)
                    }
                    oxc::MethodDefinitionKind::Set => {
                        (types::object::PropertyValue::Set(fn_loc, fn_ty), false)
                    }
                    oxc::MethodDefinitionKind::Constructor | oxc::MethodDefinitionKind::Method => (
                        types::object::PropertyValue::Init(Some(types::Type::new(
                            types::TypeInner::Function {
                                loc: fn_loc,
                                inner: Arc::new(fn_ty),
                            },
                        ))),
                        true,
                    ),
                };
                Some(types::object::Property::NormalProperty(
                    types::object::NormalProperty {
                        loc,
                        key: self.convert_object_property_key_with_leading(&m.key, m.span.start),
                        value,
                        optional: m.optional,
                        static_: m.r#static,
                        proto: false,
                        method: is_method,
                        abstract_: m.r#type
                            == oxc::MethodDefinitionType::TSAbstractMethodDefinition,
                        override_: m.r#override,
                        variance: None,
                        ts_accessibility: m
                            .accessibility
                            .map(|acc| self.convert_ts_accessibility(acc, m.span.start)),
                        init: None,
                        comments: self.leading_comments_for(m.span.start),
                    },
                ))
            }
            oxc::ClassElement::PropertyDefinition(p) => {
                let loc = self.spans.loc(p.span);
                if let oxc::PropertyKey::PrivateIdentifier(priv_id) = &p.key {
                    return Some(types::object::Property::PrivateField(
                        types::object::PrivateField {
                            loc,
                            key: self.convert_private_identifier_with_comments(priv_id),
                            comments: self.leading_comments_for(p.span.start),
                        },
                    ));
                }
                let variance = self.make_variance(p.span.start, p.readonly, p.writeonly);
                Some(types::object::Property::NormalProperty(
                    types::object::NormalProperty {
                        loc,
                        key: self.convert_object_property_key_with_leading(&p.key, p.span.start),
                        value: types::object::PropertyValue::Init(
                            p.type_annotation
                                .as_deref()
                                .map(|a| self.convert_type(&a.type_annotation)),
                        ),
                        optional: p.optional,
                        static_: p.r#static,
                        proto: false,
                        method: false,
                        abstract_: p.r#type
                            == oxc::PropertyDefinitionType::TSAbstractPropertyDefinition,
                        override_: p.r#override,
                        variance,
                        ts_accessibility: p
                            .accessibility
                            .map(|acc| self.convert_ts_accessibility(acc, p.span.start)),
                        init: p.value.as_ref().map(|e| self.convert_expression(e)),
                        comments: self.leading_comments_for(p.span.start),
                    },
                ))
            }
            oxc::ClassElement::TSIndexSignature(idx) => Some(types::object::Property::Indexer(
                self.convert_ts_index_signature(idx),
            )),
            oxc::ClassElement::FlowObjectTypeIndexer(idx) => Some(
                types::object::Property::Indexer(self.convert_flow_indexer(idx)),
            ),
            oxc::ClassElement::FlowObjectTypeCallProperty(call) => {
                let loc = self.spans.loc(call.span);
                let fn_loc = self.spans.loc(call.value.span);
                Some(types::object::Property::CallProperty(
                    types::object::CallProperty {
                        loc,
                        value: (fn_loc, self.convert_flow_function_type(&call.value)),
                        static_: call.r#static,
                        comments: None,
                    },
                ))
            }
            oxc::ClassElement::AccessorProperty(_) | oxc::ClassElement::StaticBlock(_) => None,
        }
    }

    fn convert_type_alias_declaration(
        &self,
        ta: &oxc::TSTypeAliasDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(ta.span);
        let alias = Arc::new(stmt::TypeAlias {
            id: literal::convert_binding_identifier(&self.spans, &ta.id),
            tparams: ta
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            right: self.convert_type(&ta.type_annotation),
            comments: self.comments_for(ta.span),
        });
        if ta.declare {
            stmt::Statement::new(stmt::StatementInner::DeclareTypeAlias { loc, inner: alias })
        } else {
            stmt::Statement::new(stmt::StatementInner::TypeAlias { loc, inner: alias })
        }
    }

    fn convert_opaque_type_declaration(
        &self,
        op: &oxc::FlowOpaqueTypeDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(op.span);
        let opaque = Arc::new(stmt::OpaqueType {
            id: literal::convert_binding_identifier(&self.spans, &op.id),
            tparams: op
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            impl_type: op.impl_type.as_ref().map(|t| self.convert_type(t)),
            lower_bound: op.lower_bound.as_ref().map(|t| self.convert_type(t)),
            upper_bound: op.upper_bound.as_ref().map(|t| self.convert_type(t)),
            legacy_upper_bound: op.legacy_upper_bound.as_ref().map(|t| self.convert_type(t)),
            comments: self.comments_for(op.span),
        });
        if op.declare || op.impl_type.is_none() {
            stmt::Statement::new(stmt::StatementInner::DeclareOpaqueType { loc, inner: opaque })
        } else {
            stmt::Statement::new(stmt::StatementInner::OpaqueType { loc, inner: opaque })
        }
    }

    fn convert_interface_declaration(
        &self,
        iface: &oxc::TSInterfaceDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(iface.span);
        let decl = Arc::new(stmt::Interface {
            id: literal::convert_binding_identifier(&self.spans, &iface.id),
            tparams: iface
                .type_parameters
                .as_deref()
                .map(|tp| self.convert_type_params(tp)),
            extends: iface
                .extends
                .iter()
                .map(|h| self.convert_interface_heritage(h))
                .collect(),
            body: (
                self.spans.loc(iface.body.span),
                self.convert_signatures_to_object(&iface.body.body, false, false),
            ),
            comments: self.comments_for(iface.span),
        });
        if iface.declare {
            stmt::Statement::new(stmt::StatementInner::DeclareInterface { loc, inner: decl })
        } else {
            stmt::Statement::new(stmt::StatementInner::InterfaceDeclaration { loc, inner: decl })
        }
    }

    fn convert_enum_declaration(
        &self,
        en: &oxc::TSEnumDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(en.span);
        let explicit_type = en.body.explicit_type.map(|et| {
            let flow_et = match et {
                oxc::FlowEnumExplicitType::Boolean => stmt::enum_declaration::ExplicitType::Boolean,
                oxc::FlowEnumExplicitType::Number => stmt::enum_declaration::ExplicitType::Number,
                oxc::FlowEnumExplicitType::String => stmt::enum_declaration::ExplicitType::String,
                oxc::FlowEnumExplicitType::Symbol => stmt::enum_declaration::ExplicitType::Symbol,
                oxc::FlowEnumExplicitType::BigInt => stmt::enum_declaration::ExplicitType::BigInt,
            };
            (self.spans.point_loc(en.body.span.start), flow_et)
        });
        let members = en
            .body
            .members
            .iter()
            .map(|m| self.convert_enum_member(m))
            .collect();
        let has_unknown_members = en
            .body
            .has_unknown_members
            .then(|| self.spans.point_loc(en.body.span.end));
        let decl = Arc::new(stmt::EnumDeclaration {
            id: literal::convert_binding_identifier(&self.spans, &en.id),
            body: stmt::enum_declaration::Body {
                loc: self.spans.loc(en.body.span),
                members,
                explicit_type,
                has_unknown_members,
                comments: None,
            },
            const_: en.r#const,
            comments: self.comments_for(en.span),
        });
        if en.declare {
            stmt::Statement::new(stmt::StatementInner::DeclareEnum { loc, inner: decl })
        } else {
            stmt::Statement::new(stmt::StatementInner::EnumDeclaration { loc, inner: decl })
        }
    }

    fn convert_enum_member(
        &self,
        m: &oxc::TSEnumMember<'_>,
    ) -> stmt::enum_declaration::Member<Loc> {
        let loc = self.spans.loc(m.span);
        let id = match &m.id {
            oxc::TSEnumMemberName::Identifier(ident) => {
                stmt::enum_declaration::MemberName::Identifier(
                    self.convert_identifier_name_with_comments(ident),
                )
            }
            oxc::TSEnumMemberName::String(s) => {
                let mut lit = literal::convert_string_literal(&self.spans, s);
                lit.comments = self.leading_comments_for(s.span.start);
                stmt::enum_declaration::MemberName::StringLiteral(self.spans.loc(s.span), lit)
            }
            oxc::TSEnumMemberName::ComputedString(s) => {
                let mut lit = literal::convert_string_literal(&self.spans, s);
                let lbrack_start = crate::span::find_token_byte(
                    self.spans.source_text(),
                    m.span.start,
                    s.span.start,
                    b'[',
                )
                .unwrap_or(m.span.start);
                lit.comments = self.leading_comments_for(lbrack_start);
                stmt::enum_declaration::MemberName::StringLiteral(self.spans.loc(s.span), lit)
            }
            oxc::TSEnumMemberName::ComputedTemplateString(tpl) => {
                let raw = self.spans.slice(tpl.span);
                let value = match tpl.quasis.first() {
                    Some(q) => match q.value.cooked {
                        Some(cooked) => literal::js_str_to_smol(cooked),
                        None => flow_data_structure_wrapper::smol_str::FlowSmolStr::new(
                            q.value.raw.as_str(),
                        ),
                    },
                    None => flow_data_structure_wrapper::smol_str::FlowSmolStr::new_inline(""),
                };
                stmt::enum_declaration::MemberName::StringLiteral(
                    self.spans.loc(tpl.span),
                    ast::StringLiteral {
                        value,
                        raw: flow_data_structure_wrapper::smol_str::FlowSmolStr::new(raw),
                        comments: self.leading_comments_for(m.span.start),
                    },
                )
            }
        };
        match &m.initializer {
            None => stmt::enum_declaration::Member::DefaultedMember(
                stmt::enum_declaration::DefaultedMember { loc, id },
            ),
            Some(init) => {
                let init_loc = self.spans.loc(init.span());
                match init {
                    oxc::Expression::BooleanLiteral(b) => {
                        stmt::enum_declaration::Member::BooleanMember(
                            stmt::enum_declaration::InitializedMember {
                                loc,
                                id,
                                init: (init_loc, literal::convert_boolean_literal(b)),
                            },
                        )
                    }
                    oxc::Expression::NumericLiteral(n) => {
                        stmt::enum_declaration::Member::NumberMember(
                            stmt::enum_declaration::InitializedMember {
                                loc,
                                id,
                                init: (init_loc, literal::convert_numeric_literal(&self.spans, n)),
                            },
                        )
                    }
                    oxc::Expression::StringLiteral(s) => {
                        stmt::enum_declaration::Member::StringMember(
                            stmt::enum_declaration::InitializedMember {
                                loc,
                                id,
                                init: (init_loc, literal::convert_string_literal(&self.spans, s)),
                            },
                        )
                    }
                    oxc::Expression::BigIntLiteral(b) => {
                        stmt::enum_declaration::Member::BigIntMember(
                            stmt::enum_declaration::InitializedMember {
                                loc,
                                id,
                                init: (init_loc, literal::convert_bigint_literal(&self.spans, b)),
                            },
                        )
                    }
                    oxc::Expression::UnaryExpression(u)
                        if matches!(
                            u.operator,
                            UnaryOperator::UnaryNegation | UnaryOperator::UnaryPlus
                        ) =>
                    {
                        let is_neg = u.operator == UnaryOperator::UnaryNegation;
                        let raw = flow_data_structure_wrapper::smol_str::FlowSmolStr::new(
                            self.spans.slice(u.span),
                        );
                        match &u.argument {
                            oxc::Expression::NumericLiteral(n) => {
                                stmt::enum_declaration::Member::NumberMember(
                                    stmt::enum_declaration::InitializedMember {
                                        loc,
                                        id,
                                        init: (
                                            init_loc,
                                            ast::NumberLiteral {
                                                value: if is_neg { -n.value } else { n.value },
                                                raw,
                                                comments: None,
                                            },
                                        ),
                                    },
                                )
                            }
                            oxc::Expression::BigIntLiteral(b) => {
                                let parsed = b.value.as_str().parse::<i64>().ok();
                                let value = parsed
                                    .and_then(|v| if is_neg { v.checked_neg() } else { Some(v) });
                                stmt::enum_declaration::Member::BigIntMember(
                                    stmt::enum_declaration::InitializedMember {
                                        loc,
                                        id,
                                        init: (
                                            init_loc,
                                            ast::BigIntLiteral {
                                                value,
                                                raw,
                                                comments: None,
                                            },
                                        ),
                                    },
                                )
                            }
                            _ => stmt::enum_declaration::Member::DefaultedMember(
                                stmt::enum_declaration::DefaultedMember { loc, id },
                            ),
                        }
                    }
                    _ => stmt::enum_declaration::Member::DefaultedMember(
                        stmt::enum_declaration::DefaultedMember { loc, id },
                    ),
                }
            }
        }
    }

    fn convert_flow_declare_class(
        &self,
        dc: &oxc::FlowDeclareClass<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(dc.span);
        stmt::Statement::new(stmt::StatementInner::DeclareClass {
            loc,
            inner: Arc::new(stmt::DeclareClass {
                id: literal::convert_binding_identifier(&self.spans, &dc.id),
                tparams: dc
                    .type_parameters
                    .as_deref()
                    .map(|tp| self.convert_type_params(tp)),
                body: (
                    self.spans.loc(dc.body.span),
                    self.convert_signatures_to_object(&dc.body.body, false, false),
                ),
                extends: dc
                    .extends
                    .as_ref()
                    .map(|e| self.convert_flow_declare_class_extends(e)),
                mixins: dc
                    .mixins
                    .iter()
                    .map(|m| self.convert_interface_heritage(m))
                    .collect(),
                implements: self.convert_class_implements(
                    &dc.implements,
                    dc.mixins
                        .last()
                        .map(|m| m.span.end)
                        .or_else(|| dc.extends.as_ref().map(|e| e.span().end))
                        .or_else(|| dc.type_parameters.as_deref().map(|tp| tp.span.end))
                        .unwrap_or(dc.id.span.end),
                ),
                abstract_: dc.r#abstract,
                comments: self.comments_for(dc.span),
            }),
        })
    }

    fn convert_flow_declare_class_extends(
        &self,
        ext: &oxc::FlowDeclareClassExtends<'_>,
    ) -> (Loc, stmt::DeclareClassExtends<Loc, Loc>) {
        match ext {
            oxc::FlowDeclareClassExtends::TSInterfaceHeritage(h) => {
                let (h_loc, generic) = self.convert_interface_heritage(h);
                (h_loc, stmt::DeclareClassExtends::ExtendsIdent(generic))
            }
            oxc::FlowDeclareClassExtends::FlowDeclareClassExtendsCall(call) => {
                let callee_loc = self.spans.loc(call.callee.span());
                let callee_gen = types::Generic {
                    id: self.convert_ts_type_name(&call.callee),
                    targs: call
                        .type_arguments
                        .as_deref()
                        .map(|a| self.convert_type_args(a)),
                    comments: None,
                };
                (
                    self.spans.loc(call.span),
                    stmt::DeclareClassExtends::ExtendsCall {
                        callee: (callee_loc, callee_gen),
                        arg: Box::new(self.convert_flow_declare_class_extends(&call.argument)),
                    },
                )
            }
        }
    }

    fn convert_flow_declare_function(
        &self,
        df: &oxc::FlowDeclareFunction<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(df.span);
        let fn_start = df.type_annotation.span.start.max(df.id.span.end);
        let fn_loc = self.spans.loc(Span::new(
            fn_start,
            df.type_annotation.span.end.max(fn_start),
        ));
        stmt::Statement::new(stmt::StatementInner::DeclareFunction {
            loc,
            inner: Arc::new(stmt::DeclareFunction {
                id: Some(literal::convert_binding_identifier(&self.spans, &df.id)),
                annot: types::Annotation {
                    loc: fn_loc.dupe(),
                    annotation: types::Type::new(types::TypeInner::Function {
                        loc: fn_loc,
                        inner: Arc::new(self.convert_flow_function_type(&df.type_annotation)),
                    }),
                },
                predicate: None,
                comments: self.comments_for(df.span),
                implicit_declare: false,
            }),
        })
    }

    fn convert_flow_component_declaration(
        &self,
        comp: &oxc::FlowComponentDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(comp.span);
        let params = stmt::component_params::Params {
            loc: self.spans.loc(comp.params.span),
            params: comp
                .params
                .items
                .iter()
                .map(|p| stmt::component_params::Param {
                    loc: self.spans.loc(p.span),
                    name: self.convert_flow_component_param_name(&p.name),
                    local: self.convert_binding_pattern(
                        &p.local,
                        p.type_annotation.as_deref(),
                        p.optional,
                    ),
                    default: p.initializer.as_ref().map(|e| self.convert_expression(e)),
                    shorthand: p.shorthand,
                })
                .collect(),
            rest: comp
                .params
                .rest
                .as_deref()
                .map(|r| stmt::component_params::RestParam {
                    loc: self.spans.loc(r.span),
                    argument: self.convert_binding_pattern(
                        &r.argument,
                        r.type_annotation.as_deref(),
                        r.optional,
                    ),
                    comments: self.leading_comments_for(r.span.start),
                }),
            comments: None,
        };
        let renders = self
            .convert_component_renders_annotation(comp.renders.as_deref(), comp.params.span.end);
        let id = literal::convert_binding_identifier(&self.spans, &comp.id);
        let tparams = comp
            .type_parameters
            .as_deref()
            .map(|tp| self.convert_type_params(tp));

        if comp.declare || (comp.body.is_none() && self.is_ambient()) {
            stmt::Statement::new(stmt::StatementInner::DeclareComponent {
                loc,
                inner: Arc::new(stmt::DeclareComponent {
                    id,
                    tparams,
                    params,
                    renders,
                    comments: self.comments_for(comp.span),
                }),
            })
        } else {
            let body = comp.body.as_deref().map(|b| self.convert_function_body(b));
            let sig_end = comp
                .renders
                .as_deref()
                .map_or(comp.params.span.end, |r| r.span.end);
            stmt::Statement::new(stmt::StatementInner::ComponentDeclaration {
                loc,
                inner: Arc::new(stmt::ComponentDeclaration {
                    id,
                    tparams,
                    params,
                    renders,
                    body,
                    comments: self.comments_for(comp.span),
                    sig_loc: self.spans.loc(Span::new(comp.span.start, sig_end)),
                    async_: comp.r#async,
                }),
            })
        }
    }

    fn convert_external_module_declaration(
        &self,
        m: &oxc::TSExternalModuleDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(m.span);
        let body = self.with_ambient(|| match &m.body {
            Some(block) => self.convert_ts_module_block(block),
            None => (
                self.spans.point_loc(m.span.end),
                stmt::Block {
                    body: Arc::from([]),
                    comments: None,
                },
            ),
        });
        stmt::Statement::new(stmt::StatementInner::DeclareModule {
            loc,
            inner: Arc::new(stmt::DeclareModule {
                id: stmt::declare_module::Id::Literal((
                    self.spans.loc(m.id.span),
                    literal::convert_string_literal(&self.spans, &m.id),
                )),
                body,
                comments: self.comments_for(m.span),
            }),
        })
    }

    fn convert_namespace_declaration(
        &self,
        ns: &oxc::TSNamespaceDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(ns.span);
        let convert_body = || match &ns.body {
            oxc::TSNamespaceDeclarationBody::TSModuleBlock(b) => self.convert_ts_module_block(b),
            oxc::TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => {
                let inner_stmt = self.convert_namespace_declaration(inner);
                (
                    self.spans.loc(inner.span),
                    stmt::Block {
                        body: Arc::from([inner_stmt]),
                        comments: None,
                    },
                )
            }
        };
        let body = if ns.declare {
            self.with_ambient(convert_body)
        } else {
            convert_body()
        };
        // In Flow files, unquoted `declare module Foo { ... }` produces a DeclareModule
        // (unlike TS `.d.ts` where `declare module Foo { ... }` is a DeclareNamespace).
        if self.is_flow && ns.kind == oxc::TSNamespaceDeclarationKind::Module {
            return stmt::Statement::new(stmt::StatementInner::DeclareModule {
                loc,
                inner: Arc::new(stmt::DeclareModule {
                    id: stmt::declare_module::Id::Identifier(literal::convert_binding_identifier(
                        &self.spans,
                        &ns.id,
                    )),
                    body,
                    comments: self.comments_for(ns.span),
                }),
            });
        }
        let keyword = match ns.kind {
            oxc::TSNamespaceDeclarationKind::Namespace => {
                stmt::declare_namespace::Keyword::Namespace
            }
            oxc::TSNamespaceDeclarationKind::Module => stmt::declare_namespace::Keyword::Module,
        };
        stmt::Statement::new(stmt::StatementInner::DeclareNamespace {
            loc,
            inner: Arc::new(stmt::DeclareNamespace {
                id: stmt::declare_namespace::Id::Local(literal::convert_binding_identifier(
                    &self.spans,
                    &ns.id,
                )),
                body,
                implicit_declare: !ns.declare,
                comments: self.comments_for(ns.span),
                keyword,
            }),
        })
    }

    fn convert_global_declaration(
        &self,
        g: &oxc::TSGlobalDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(g.span);
        let body = self.with_ambient(|| self.convert_ts_module_block(&g.body));
        stmt::Statement::new(stmt::StatementInner::DeclareNamespace {
            loc,
            inner: Arc::new(stmt::DeclareNamespace {
                id: stmt::declare_namespace::Id::Global(literal::make_identifier(
                    self.spans.loc(g.global_span),
                    "global",
                )),
                body,
                implicit_declare: !g.declare,
                comments: self.comments_for(g.span),
                keyword: stmt::declare_namespace::Keyword::Namespace,
            }),
        })
    }

    fn convert_ts_module_block(
        &self,
        block: &oxc::TSModuleBlock<'_>,
    ) -> (Loc, stmt::Block<Loc, Loc>) {
        let mut stmts = Vec::with_capacity(block.directives.len() + block.body.len());
        for dir in &block.directives {
            stmts.push(literal::convert_directive(
                &self.spans,
                dir,
                self.module_ref_prefix.as_deref(),
            ));
        }
        for s in &block.body {
            stmts.push(self.convert_statement(s));
        }
        (
            self.spans.loc(block.span),
            stmt::Block {
                body: Arc::from(stmts),
                comments: None,
            },
        )
    }

    fn convert_import_equals_declaration(
        &self,
        ie: &oxc::TSImportEqualsDeclaration<'_>,
        is_export: bool,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(ie.span);
        let module_reference = match &ie.module_reference {
            oxc::TSModuleReference::ExternalModuleReference(ext) => {
                stmt::import_equals_declaration::ModuleReference::ExternalModuleReference(
                    self.spans.loc(ext.expression.span),
                    literal::convert_string_literal(&self.spans, &ext.expression),
                )
            }
            oxc::TSModuleReference::IdentifierReference(id) => {
                stmt::import_equals_declaration::ModuleReference::Identifier(
                    types::generic::Identifier::Unqualified(literal::convert_identifier_reference(
                        &self.spans,
                        id,
                    )),
                )
            }
            oxc::TSModuleReference::QualifiedName(q) => {
                stmt::import_equals_declaration::ModuleReference::Identifier(
                    types::generic::Identifier::Qualified(Arc::new(types::generic::Qualified {
                        loc: self.spans.loc(q.span),
                        qualification: self.convert_ts_type_name(&q.left),
                        id: literal::convert_identifier_name(&self.spans, &q.right),
                    })),
                )
            }
        };
        stmt::Statement::new(stmt::StatementInner::ImportEqualsDeclaration {
            loc,
            inner: Arc::new(stmt::ImportEqualsDeclaration {
                id: literal::convert_binding_identifier(&self.spans, &ie.id),
                module_reference,
                import_kind: convert_import_kind(ie.import_kind),
                is_export,
                comments: None,
            }),
        })
    }

    fn convert_import_declaration(
        &self,
        imp: &oxc::ImportDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(imp.span);
        let mut default = None;
        let mut named = Vec::new();
        let mut namespace = None;

        if let Some(specs) = &imp.specifiers {
            for spec in specs {
                match spec {
                    oxc::ImportDeclarationSpecifier::ImportDefaultSpecifier(d) => {
                        default = Some(stmt::import_declaration::DefaultIdentifier {
                            identifier: literal::convert_binding_identifier(&self.spans, &d.local),
                            remote_default_name_def_loc: None,
                        });
                    }
                    oxc::ImportDeclarationSpecifier::ImportNamespaceSpecifier(ns) => {
                        namespace = Some((
                            self.spans.loc(ns.span),
                            literal::convert_binding_identifier(&self.spans, &ns.local),
                        ));
                    }
                    oxc::ImportDeclarationSpecifier::ImportSpecifier(s) => {
                        let remote = self.convert_module_export_name(&s.imported);
                        let local_ident =
                            literal::convert_binding_identifier(&self.spans, &s.local);
                        let local = (remote.name != local_ident.name
                            || remote.loc != local_ident.loc)
                            .then_some(local_ident);
                        let kind = match s.import_kind {
                            oxc::ImportOrExportKind::Value => None,
                            oxc::ImportOrExportKind::Type => Some(stmt::ImportKind::ImportType),
                            oxc::ImportOrExportKind::Typeof => Some(stmt::ImportKind::ImportTypeof),
                        };
                        named.push(stmt::import_declaration::NamedSpecifier {
                            kind,
                            kind_loc: kind.as_ref().map(|_| self.spans.point_loc(s.span.start)),
                            local,
                            remote,
                            remote_name_def_loc: None,
                        });
                    }
                }
            }
        }

        let specifiers = if let Some(ns) = namespace {
            Some(stmt::import_declaration::Specifier::ImportNamespaceSpecifier(ns))
        } else if !named.is_empty()
            || (imp.specifiers.as_ref().is_some_and(|s| s.is_empty()) && default.is_none())
        {
            Some(stmt::import_declaration::Specifier::ImportNamedSpecifiers(
                named,
            ))
        } else {
            None
        };

        let attributes = imp
            .with_clause
            .as_deref()
            .map(|wc| self.convert_with_clause(wc));

        stmt::Statement::new(stmt::StatementInner::ImportDeclaration {
            loc,
            inner: Arc::new(stmt::ImportDeclaration {
                import_kind: convert_import_kind(imp.import_kind),
                phase: imp.phase.and_then(convert_import_phase),
                source: (
                    self.spans.loc(imp.source.span),
                    literal::convert_string_literal(&self.spans, &imp.source),
                ),
                default,
                specifiers,
                attributes,
                comments: None,
            }),
        })
    }

    fn convert_with_clause(
        &self,
        wc: &oxc::WithClause<'_>,
    ) -> (
        Loc,
        Vec<stmt::import_declaration::ImportAttribute<Loc, Loc>>,
    ) {
        let attrs = wc
            .with_entries
            .iter()
            .map(|attr| {
                let key = match &attr.key {
                    oxc::ImportAttributeKey::Identifier(id) => {
                        stmt::import_declaration::ImportAttributeKey::Identifier(
                            literal::convert_identifier_name(&self.spans, id),
                        )
                    }
                    oxc::ImportAttributeKey::StringLiteral(s) => {
                        stmt::import_declaration::ImportAttributeKey::StringLiteral(
                            self.spans.loc(s.span),
                            literal::convert_string_literal(&self.spans, s),
                        )
                    }
                };
                stmt::import_declaration::ImportAttribute {
                    loc: self.spans.loc(attr.span),
                    key,
                    value: (
                        self.spans.loc(attr.value.span),
                        literal::convert_string_literal(&self.spans, &attr.value),
                    ),
                }
            })
            .collect();
        (self.spans.loc(wc.span), attrs)
    }

    fn convert_module_export_name(
        &self,
        name: &oxc::ModuleExportName<'_>,
    ) -> ast::Identifier<Loc, Loc> {
        match name {
            oxc::ModuleExportName::IdentifierName(id) => {
                literal::convert_identifier_name(&self.spans, id)
            }
            oxc::ModuleExportName::IdentifierReference(id) => {
                literal::convert_identifier_reference(&self.spans, id)
            }
            oxc::ModuleExportName::StringLiteral(s) => {
                literal::make_identifier(self.spans.loc(s.span), &literal::js_str_to_smol(s.value))
            }
        }
    }

    fn convert_export_declaration(
        &self,
        ed: &oxc::ExportDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(ed.span);
        if let oxc::Declaration::TSImportEqualsDeclaration(ie) = &ed.declaration {
            return self.convert_import_equals_declaration(ie, true);
        }
        let declaration = self.convert_declaration(&ed.declaration);
        if let Some(declare_decl) = statement_to_declare_export_decl(&declaration) {
            return stmt::Statement::new(stmt::StatementInner::DeclareExportDeclaration {
                loc,
                inner: Arc::new(stmt::DeclareExportDeclaration {
                    default: None,
                    declaration: Some(declare_decl),
                    specifiers: None,
                    source: None,
                    comments: self.comments_for(ed.span),
                }),
            });
        }
        let export_kind = match &ed.declaration {
            oxc::Declaration::TSTypeAliasDeclaration(_)
            | oxc::Declaration::TSInterfaceDeclaration(_)
            | oxc::Declaration::FlowOpaqueTypeDeclaration(_) => stmt::ExportKind::ExportType,
            _ => stmt::ExportKind::ExportValue,
        };
        stmt::Statement::new(stmt::StatementInner::ExportNamedDeclaration {
            loc,
            inner: Arc::new(stmt::ExportNamedDeclaration {
                declaration: Some(declaration),
                specifiers: None,
                source: None,
                attributes: None,
                export_kind,
                phase: None,
                comments: self.comments_for(ed.span),
            }),
        })
    }

    fn convert_export_named_declaration(
        &self,
        en: &oxc::ExportNamedDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(en.span);
        let specifiers = en
            .specifiers
            .iter()
            .map(|s| self.convert_export_specifier(s, false))
            .collect();
        let specifiers = Some(stmt::export_named_declaration::Specifier::ExportSpecifiers(
            specifiers,
        ));
        let export_kind = convert_export_kind(en.export_kind);
        if export_kind == stmt::ExportKind::ExportValue
            && crate::span::starts_with_keyword(self.spans.slice(en.span), "declare")
        {
            return stmt::Statement::new(stmt::StatementInner::DeclareExportDeclaration {
                loc,
                inner: Arc::new(stmt::DeclareExportDeclaration {
                    default: None,
                    declaration: None,
                    specifiers,
                    source: None,
                    comments: self.comments_for(en.span),
                }),
            });
        }
        stmt::Statement::new(stmt::StatementInner::ExportNamedDeclaration {
            loc,
            inner: Arc::new(stmt::ExportNamedDeclaration {
                declaration: None,
                specifiers,
                source: None,
                attributes: None,
                export_kind,
                phase: None,
                comments: self.comments_for(en.span),
            }),
        })
    }

    fn convert_export_from_declaration(
        &self,
        ef: &oxc::ExportFromDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(ef.span);
        let specifiers = ef
            .specifiers
            .iter()
            .map(|s| self.convert_export_specifier(s, true))
            .collect();
        let specifiers = Some(stmt::export_named_declaration::Specifier::ExportSpecifiers(
            specifiers,
        ));
        let source = Some((
            self.spans.loc(ef.source.span),
            literal::convert_string_literal(&self.spans, &ef.source),
        ));
        let export_kind = convert_export_kind(ef.export_kind);
        if export_kind == stmt::ExportKind::ExportValue
            && crate::span::starts_with_keyword(self.spans.slice(ef.span), "declare")
        {
            return stmt::Statement::new(stmt::StatementInner::DeclareExportDeclaration {
                loc,
                inner: Arc::new(stmt::DeclareExportDeclaration {
                    default: None,
                    declaration: None,
                    specifiers,
                    source,
                    comments: self.comments_for(ef.span),
                }),
            });
        }
        stmt::Statement::new(stmt::StatementInner::ExportNamedDeclaration {
            loc,
            inner: Arc::new(stmt::ExportNamedDeclaration {
                declaration: None,
                specifiers,
                source,
                attributes: ef
                    .with_clause
                    .as_deref()
                    .map(|wc| self.convert_with_clause(wc)),
                export_kind,
                phase: None,
                comments: self.comments_for(ef.span),
            }),
        })
    }

    fn convert_export_all_declaration(
        &self,
        ea: &oxc::ExportAllDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(ea.span);
        let export_kind = convert_export_kind(ea.export_kind);
        let mut specifier = ea
            .exported
            .as_ref()
            .map(|n| self.convert_module_export_name(n));
        // `flow_type_sig` panics on `export type * as NS from '...'`; report a
        // parse error and drop the namespace specifier to preserve the invariant.
        if export_kind == stmt::ExportKind::ExportType && specifier.is_some() {
            self.push_error(
                loc.dupe(),
                flow_parser::parse_error::ParseError::Unexpected(
                    "`export type * as` is not supported".to_owned(),
                ),
            );
            specifier = None;
        }
        let batch_start = crate::span::find_token_byte(
            self.spans.source_text(),
            ea.span.start,
            ea.span.end,
            b'*',
        )
        .unwrap_or(ea.span.start);
        let batch_loc = self
            .spans
            .loc(Span::new(batch_start, (batch_start + 1).min(ea.span.end)));
        let specifiers = Some(
            stmt::export_named_declaration::Specifier::ExportBatchSpecifier(
                stmt::export_named_declaration::ExportBatchSpecifier {
                    loc: batch_loc,
                    specifier,
                },
            ),
        );
        let source = Some((
            self.spans.loc(ea.source.span),
            literal::convert_string_literal(&self.spans, &ea.source),
        ));
        if export_kind == stmt::ExportKind::ExportValue
            && crate::span::starts_with_keyword(self.spans.slice(ea.span), "declare")
        {
            return stmt::Statement::new(stmt::StatementInner::DeclareExportDeclaration {
                loc,
                inner: Arc::new(stmt::DeclareExportDeclaration {
                    default: None,
                    declaration: None,
                    specifiers,
                    source,
                    comments: self.comments_for(ea.span),
                }),
            });
        }
        stmt::Statement::new(stmt::StatementInner::ExportNamedDeclaration {
            loc,
            inner: Arc::new(stmt::ExportNamedDeclaration {
                declaration: None,
                specifiers,
                source,
                attributes: ea
                    .with_clause
                    .as_deref()
                    .map(|wc| self.convert_with_clause(wc)),
                export_kind,
                phase: None,
                comments: self.comments_for(ea.span),
            }),
        })
    }

    fn convert_export_specifier(
        &self,
        s: &oxc::ExportSpecifier<'_>,
        from_remote: bool,
    ) -> stmt::export_named_declaration::ExportSpecifier<Loc, Loc> {
        let local = self.convert_module_export_name(&s.local);
        let exported_ident = self.convert_module_export_name(&s.exported);
        let exported = (exported_ident.name != local.name || exported_ident.loc != local.loc)
            .then_some(exported_ident);
        stmt::export_named_declaration::ExportSpecifier {
            loc: self.spans.loc(s.span),
            local,
            exported,
            export_kind: convert_export_kind(s.export_kind),
            from_remote,
            imported_name_def_loc: None,
        }
    }

    fn convert_export_default_declaration(
        &self,
        ed: &oxc::ExportDefaultDeclaration<'_>,
    ) -> stmt::Statement<Loc, Loc> {
        let loc = self.spans.loc(ed.span);
        let default_loc = crate::span::find_keyword(
            self.spans.source_text(),
            ed.span.start,
            ed.declaration.span().start,
            "default",
        )
        .map_or_else(
            || self.spans.point_loc(ed.span.start),
            |sp| self.spans.loc(sp),
        );
        let comments = self.comments_for(ed.span);
        if let oxc::ExportDefaultDeclarationKind::FlowDeclareDefaultType(ta) = &ed.declaration {
            return stmt::Statement::new(stmt::StatementInner::DeclareExportDeclaration {
                loc,
                inner: Arc::new(stmt::DeclareExportDeclaration {
                    default: Some(default_loc),
                    declaration: Some(stmt::declare_export_declaration::Declaration::DefaultType {
                        type_: Arc::new(self.convert_type(&ta.type_annotation)),
                    }),
                    specifiers: None,
                    source: None,
                    comments,
                }),
            });
        }

        let converted_decl = match &ed.declaration {
            oxc::ExportDefaultDeclarationKind::FlowDeclareClass(dc) => {
                Some(self.convert_flow_declare_class(dc))
            }
            oxc::ExportDefaultDeclarationKind::FlowDeclareFunction(df) => {
                Some(self.convert_flow_declare_function(df))
            }
            oxc::ExportDefaultDeclarationKind::FunctionDeclaration(f) => {
                Some(self.convert_function_declaration(f))
            }
            oxc::ExportDefaultDeclarationKind::ClassDeclaration(c) => {
                Some(self.convert_class_declaration(c))
            }
            oxc::ExportDefaultDeclarationKind::TSInterfaceDeclaration(i) => {
                Some(self.convert_interface_declaration(i))
            }
            oxc::ExportDefaultDeclarationKind::TSEnumDeclaration(e) => {
                Some(self.convert_enum_declaration(e))
            }
            oxc::ExportDefaultDeclarationKind::FlowComponentDeclaration(c) => {
                Some(self.convert_flow_component_declaration(c))
            }
            _ => None,
        };

        if let Some(decl_stmt) = converted_decl {
            // `declare export default` of function/class/enum/component (or bodyless TS
            // `export default function`) must be `DeclareExportDeclaration`, otherwise
            // `flow_type_sig` and `flow_typing_statement` panic.
            if let Some(declare_decl) = statement_to_declare_export_decl(&decl_stmt) {
                return stmt::Statement::new(stmt::StatementInner::DeclareExportDeclaration {
                    loc,
                    inner: Arc::new(stmt::DeclareExportDeclaration {
                        default: Some(default_loc),
                        declaration: Some(declare_decl),
                        specifiers: None,
                        source: None,
                        comments,
                    }),
                });
            }
            return stmt::Statement::new(stmt::StatementInner::ExportDefaultDeclaration {
                loc,
                inner: Arc::new(stmt::ExportDefaultDeclaration {
                    default: default_loc,
                    declaration: stmt::export_default_declaration::Declaration::Declaration(
                        decl_stmt,
                    ),
                    comments,
                }),
            });
        }

        let expr_decl = match ed.declaration.as_expression() {
            Some(e) => stmt::export_default_declaration::Declaration::Expression(
                self.convert_expression(e),
            ),
            None => stmt::export_default_declaration::Declaration::Expression(
                literal::make_null_literal_expr(self.spans.loc(ed.declaration.span())),
            ),
        };

        stmt::Statement::new(stmt::StatementInner::ExportDefaultDeclaration {
            loc,
            inner: Arc::new(stmt::ExportDefaultDeclaration {
                default: default_loc,
                declaration: expr_decl,
                comments,
            }),
        })
    }
}

fn statement_to_declare_export_decl(
    statement: &stmt::Statement<Loc, Loc>,
) -> Option<stmt::declare_export_declaration::Declaration<Loc, Loc>> {
    use stmt::declare_export_declaration::Declaration as D;
    match statement.0.as_ref() {
        stmt::StatementInner::DeclareVariable { loc, inner } => Some(D::Variable {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareFunction { loc, inner } => Some(D::Function {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareClass { loc, inner } => Some(D::Class {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareComponent { loc, inner } => Some(D::Component {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareTypeAlias { loc, inner } => Some(D::NamedType {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareOpaqueType { loc, inner } => Some(D::NamedOpaqueType {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareInterface { loc, inner } => Some(D::Interface {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareEnum { loc, inner } => Some(D::Enum {
            loc: loc.dupe(),
            declaration: inner.dupe(),
        }),
        stmt::StatementInner::DeclareNamespace { loc, inner } => Some(D::Namespace {
            loc: loc.dupe(),
            declaration: Box::new((**inner).clone()),
        }),
        _ => None,
    }
}

fn convert_import_kind(kind: oxc::ImportOrExportKind) -> stmt::ImportKind {
    match kind {
        oxc::ImportOrExportKind::Value => stmt::ImportKind::ImportValue,
        oxc::ImportOrExportKind::Type => stmt::ImportKind::ImportType,
        oxc::ImportOrExportKind::Typeof => stmt::ImportKind::ImportTypeof,
    }
}

fn convert_export_kind(kind: oxc::ImportOrExportKind) -> stmt::ExportKind {
    match kind {
        oxc::ImportOrExportKind::Value => stmt::ExportKind::ExportValue,
        oxc::ImportOrExportKind::Type | oxc::ImportOrExportKind::Typeof => {
            stmt::ExportKind::ExportType
        }
    }
}

#[cfg(test)]
mod tests {
    use std::ops::Deref;

    use flow_parser::file_key::FileKey;
    use flow_parser::file_key::FileKeyInner;

    use super::*;
    use crate::parse_program_file;

    fn parse_flow(src: &str) -> ast::Program<Loc, Loc> {
        let file = FileKey::new(FileKeyInner::SourceFile("test.js".to_owned()));
        let (prog, errors) = parse_program_file(None, file, Ok(src));
        assert!(
            errors.is_empty(),
            "unexpected errors for `{src}`: {errors:?}"
        );
        prog
    }

    #[test]
    fn converts_full_flow_program_with_modules_types_enums_components_and_match() {
        let src = r#"
// @flow
import type { Foo } from './foo';
import typeof Bar from './bar';
import def, { a as b } from './mod';

type Alias<T> = ?T;
opaque type ID: string = string;
interface I extends Foo { readonly x: number }
enum Color of string { Red = 'red', Green = 'green', ... }

component Greeting(name: string, ...rest: { ... }) renders Foo {
    return <div>{name}</div>;
}

hook useVal(x: number): number {
    return x + 1;
}

export function run(x: Alias<number>): number {
    match (x) {
        null => { return 0; }
        const n => { return n; }
    }
}

export type { Alias };
export default Greeting;
"#;
        let prog = parse_flow(src);
        assert_eq!(prog.statements.len(), 12);
        assert!(matches!(
            prog.statements[0].deref(),
            stmt::StatementInner::ImportDeclaration { .. }
        ));
        assert!(matches!(
            prog.statements[1].deref(),
            stmt::StatementInner::ImportDeclaration { inner, .. }
                if inner.import_kind == stmt::ImportKind::ImportTypeof
        ));
        assert!(matches!(
            prog.statements[3].deref(),
            stmt::StatementInner::TypeAlias { .. }
        ));
        assert!(matches!(
            prog.statements[4].deref(),
            stmt::StatementInner::OpaqueType { .. }
        ));
        assert!(matches!(
            prog.statements[5].deref(),
            stmt::StatementInner::InterfaceDeclaration { .. }
        ));
        assert!(matches!(
            prog.statements[6].deref(),
            stmt::StatementInner::EnumDeclaration { inner, .. }
                if inner.body.has_unknown_members.is_some()
        ));
        assert!(matches!(
            prog.statements[7].deref(),
            stmt::StatementInner::ComponentDeclaration { .. }
        ));
        assert!(matches!(
            prog.statements[8].deref(),
            stmt::StatementInner::FunctionDeclaration { inner, .. }
                if inner.effect_ == ast::function::Effect::Hook
        ));
        assert!(matches!(
            prog.statements[9].deref(),
            stmt::StatementInner::ExportNamedDeclaration { .. }
        ));
        assert!(matches!(
            prog.statements[10].deref(),
            stmt::StatementInner::ExportNamedDeclaration { inner, .. }
                if inner.export_kind == stmt::ExportKind::ExportType
        ));
        assert!(matches!(
            prog.statements[11].deref(),
            stmt::StatementInner::ExportDefaultDeclaration { .. }
        ));
    }

    #[test]
    fn converts_ambient_and_control_flow_statements() {
        let src = r#"
// @flow
declare module 'pkg' {
    declare export var x: number;
    declare export default string;
    declare module.exports: { foo: number };
}
declare class Base<T> { bar(): T }
declare function fn(x: number): string;
declare component Comp(a: number) renders Foo;

for (let i = 0; i < 10; i++) {
    if (i === 5) continue;
    try {
        switch (i) {
            case 1: break;
            default: throw new Error('x');
        }
    } catch (e) {
        while (false) {}
    } finally {
        do {} while (false);
    }
}
"#;
        let prog = parse_flow(src);
        assert_eq!(prog.statements.len(), 5);
        assert!(matches!(
            prog.statements[0].deref(),
            stmt::StatementInner::DeclareModule { .. }
        ));
        assert!(matches!(
            prog.statements[1].deref(),
            stmt::StatementInner::DeclareClass { .. }
        ));
        assert!(matches!(
            prog.statements[2].deref(),
            stmt::StatementInner::DeclareFunction { .. }
        ));
        assert!(matches!(
            prog.statements[3].deref(),
            stmt::StatementInner::DeclareComponent { .. }
        ));
        assert!(matches!(
            prog.statements[4].deref(),
            stmt::StatementInner::For { .. }
        ));
    }

    #[test]
    fn handles_adversarial_edge_cases_without_invariant_violations() {
        // 1. Invalid UTF-8 returns MalformedUnicode error
        let file = FileKey::new(FileKeyInner::SourceFile("bad.js".to_owned()));
        let (_, errs) = parse_program_file(None, file, Err(()));
        assert_eq!(errs.len(), 1);
        assert!(matches!(
            errs[0].1,
            flow_parser::parse_error::ParseError::MalformedUnicode
        ));

        // 2. .mjs supports top-level await without imports/exports
        let mjs = FileKey::new(FileKeyInner::SourceFile("mod.mjs".to_owned()));
        let (_, errs) = parse_program_file(None, mjs, Ok("await Promise.resolve(1);"));
        assert!(errs.is_empty(), "mjs top-level await failed: {errs:?}");

        // 3. `declare export default` + `declare module Foo {}` + ambient uninit vars + comments
        let src = r#"
// @flow
const before = 1;
/** @flowCustomError */
type Err = string;
declare module Foo {
    export const x: number;
}
"#;
        let prog = parse_flow(src);
        assert!(prog.comments.is_some());
        assert!(matches!(
            prog.statements[1].deref(),
            stmt::StatementInner::TypeAlias { inner, .. } if inner.comments.is_some()
        ));
        assert!(matches!(
            prog.statements[2].deref(),
            stmt::StatementInner::DeclareModule { inner, .. }
                if matches!(inner.id, stmt::declare_module::Id::Identifier(_))
                    && matches!(inner.body.1.body[0].deref(), stmt::StatementInner::DeclareExportDeclaration { .. })
        ));
        for decl_src in [
            "declare export default function defFn(): void;",
            "declare export default class DefCls {}",
            "declare export default enum DefEnum { A }",
            "declare export default component DefComp();",
        ] {
            let p = parse_flow(decl_src);
            assert!(
                matches!(
                    p.statements[0].deref(),
                    stmt::StatementInner::DeclareExportDeclaration { inner, .. }
                        if inner.default.is_some()
                ),
                "`{decl_src}` should be DeclareExportDeclaration with default: {:?}",
                p.statements[0]
            );
        }

        // 4. `export type * as NS` records a parse error and drops specifier to preserve type_sig invariant
        let ts = FileKey::new(FileKeyInner::SourceFile("a.ts".to_owned()));
        let (ts_prog, ts_errs) = parse_program_file(
            None,
            ts,
            Ok("export type * as NS from './m'; type F = ({ a }) => void;"),
        );
        assert_eq!(ts_errs.len(), 1);
        assert!(matches!(
            ts_prog.statements[0].deref(),
            stmt::StatementInner::ExportNamedDeclaration { inner, .. }
                if matches!(
                    inner.specifiers,
                    Some(stmt::export_named_declaration::Specifier::ExportBatchSpecifier(
                        stmt::export_named_declaration::ExportBatchSpecifier { specifier: None, .. }
                    ))
                )
        ));

        // 5. Multi-step optional chain `a?.b.c.d` keeps OptionalMember throughout + JSX `&amp;` decodes
        let chain_prog = parse_flow("a?.b.c.d; const el = <C a=\"&amp;\">x&lt;y</C>;");
        if let stmt::StatementInner::Expression { inner, .. } = chain_prog.statements[0].deref()
            && let ast::expression::ExpressionInner::OptionalMember { inner: outer, .. } =
                inner.expression.deref()
        {
            assert!(matches!(
                outer.member.object.deref(),
                ast::expression::ExpressionInner::OptionalMember { .. }
            ));
        } else {
            panic!("expected nested OptionalMember for a?.b.c.d");
        }
        if let stmt::StatementInner::VariableDeclaration { inner, .. } =
            chain_prog.statements[1].deref()
            && let Some(init) = &inner.declarations[0].init
            && let ast::expression::ExpressionInner::JSXElement { inner: el, .. } = init.deref()
        {
            if let ast::jsx::OpeningAttribute::Attribute(a) = &el.opening_element.attributes[0]
                && let Some(ast::jsx::attribute::Value::StringLiteral((_, lit))) = &a.value
            {
                assert_eq!(lit.value.as_str(), "&");
            } else {
                panic!("expected decoded JSX string attr");
            }
            if let ast::jsx::Child::Text { inner: txt, .. } = &el.children.1[0] {
                assert_eq!(txt.value.as_str(), "x<y");
            } else {
                panic!("expected decoded JSX text");
            }
        } else {
            panic!("expected JSXElement");
        }

        // 6. Match cases get distinct case_match_root_loc
        let match_prog = parse_flow("const m = match (x) { 1 => 2, 3 => 4 };");
        if let stmt::StatementInner::VariableDeclaration { inner, .. } =
            match_prog.statements[0].deref()
            && let Some(init) = &inner.declarations[0].init
            && let ast::expression::ExpressionInner::Match { inner: m, .. } = init.deref()
        {
            assert_ne!(
                m.cases[0].case_match_root_loc,
                m.cases[1].case_match_root_loc
            );
        } else {
            panic!("expected Match");
        }

        // 7. Switch case_test_loc spans from `case` through `test`, distinct from `test.loc()`
        let sw_prog = parse_flow("switch (x) { case 'a': break; default: break; }");
        if let stmt::StatementInner::Switch { inner: sw, .. } = sw_prog.statements[0].deref() {
            let case0 = &sw.cases[0];
            let test0 = case0.test.as_ref().expect("case 0 should have test");
            let case_test_loc = case0
                .case_test_loc
                .as_ref()
                .expect("case 0 should have case_test_loc");
            assert_ne!(case_test_loc, test0.loc());
            assert_eq!(case_test_loc.start, case0.loc.start);
            assert_eq!(case_test_loc.end, test0.loc().end);
            assert!(sw.cases[1].case_test_loc.is_none());
        } else {
            panic!("expected Switch");
        }

        // 8. Flow record declarations (including invalid-syntax recovery metadata) and expressions
        let rec_prog = parse_flow(
            "export record R<T> implements I {\n\
               a: T,\n\
               b: number = 0,\n\
               static c: string = 'x',\n\
               double(): number { return 1; }\n\
             }\n\
             const r = R<number> { a: 1, b: 2 };\n\
             record Bad = { +x?: number; }\n",
        );
        if let stmt::StatementInner::ExportNamedDeclaration { inner: exp, .. } =
            rec_prog.statements[0].deref()
            && let Some(decl) = &exp.declaration
            && let stmt::StatementInner::RecordDeclaration { inner: rec, .. } = decl.deref()
        {
            assert_eq!(rec.id.name.as_str(), "R");
            assert!(rec.tparams.is_some());
            assert!(rec.implements.is_some());
            assert_eq!(rec.body.body.len(), 4);
            assert!(rec.invalid_syntax.is_none());
        } else {
            panic!("expected exported RecordDeclaration");
        }
        if let stmt::StatementInner::VariableDeclaration { inner: vd, .. } =
            rec_prog.statements[1].deref()
            && let Some(init) = &vd.declarations[0].init
            && let ast::expression::ExpressionInner::Record {
                inner: rec_expr, ..
            } = init.deref()
        {
            assert!(rec_expr.targs.is_some());
            assert_eq!(rec_expr.properties.1.properties.len(), 2);
        } else {
            panic!("expected Record expression");
        }
        if let stmt::StatementInner::RecordDeclaration { inner: bad, .. } =
            rec_prog.statements[2].deref()
        {
            assert!(
                bad.invalid_syntax
                    .as_ref()
                    .and_then(|s| s.invalid_infix_equals.as_ref())
                    .is_some()
            );
            if let stmt::record_declaration::BodyElement::Property(p) = &bad.body.body[0] {
                let inv = p
                    .invalid_syntax
                    .as_ref()
                    .expect("expected invalid_syntax on +x?: number;");
                assert!(inv.invalid_variance.is_some());
                assert!(inv.invalid_optional.is_some());
                assert!(inv.invalid_suffix_semicolon.is_some());
            } else {
                panic!("expected RecordDeclaration Property");
            }
        } else {
            panic!("expected RecordDeclaration for Bad");
        }

        // 9. Ambient component/hook/opaque in declare namespace and hook overload signatures
        let amb_prog = parse_flow(
            "declare namespace NS {\n\
               component Card(title: string);\n\
               hook useCard(id: string): number;\n\
               opaque type Token;\n\
             }\n\
             hook useH(x: number): string;\n\
             hook useH(x: unknown): unknown { return x; }\n",
        );
        if let stmt::StatementInner::DeclareNamespace { inner: ns, .. } =
            amb_prog.statements[0].deref()
        {
            assert!(matches!(
                ns.body.1.body[0].deref(),
                stmt::StatementInner::DeclareComponent { .. }
            ));
            assert!(matches!(
                ns.body.1.body[1].deref(),
                stmt::StatementInner::DeclareFunction { .. }
            ));
            assert!(matches!(
                ns.body.1.body[2].deref(),
                stmt::StatementInner::DeclareOpaqueType { .. }
            ));
        } else {
            panic!("expected DeclareNamespace");
        }
        assert!(matches!(
            amb_prog.statements[1].deref(),
            stmt::StatementInner::DeclareFunction { inner, .. } if inner.implicit_declare
        ));

        // 10. Adapter parity: import() qualified spans, destructuring rest param, new without parens,
        // export default keyword span, match keyword span, ts_accessibility span, function sig_loc
        let imp_prog = parse_flow(
            "type T = import('./a').B.C;\n\
             type U = typeof import('./a').B;\n\
             type F = (...[x]: [] | [number]) => void;\n\
             const a = new C;\n\
             const b = new C();\n\
             const m = match (a) { 1 => 2 };\n\
             function f() {}\n\
             export default f;\n",
        );
        if let stmt::StatementInner::TypeAlias { inner: ta, .. } = imp_prog.statements[0].deref()
            && let types::TypeInner::Generic { inner: g, .. } = ta.right.deref()
            && let types::generic::Identifier::Qualified(outer) = &g.id
            && let types::generic::Identifier::Qualified(mid) = &outer.qualification
            && let types::generic::Identifier::ImportTypeAnnot(imp) = &mid.qualification
        {
            assert_eq!(imp.loc.start, outer.loc.start);
            assert!(imp.loc.end < mid.loc.end);
            assert!(mid.loc.end < outer.loc.end);
        } else {
            panic!("expected qualified ImportTypeAnnot");
        }
        if let stmt::StatementInner::TypeAlias { inner: ta, .. } = imp_prog.statements[1].deref()
            && let types::TypeInner::Typeof { inner: to, .. } = ta.right.deref()
            && let types::typeof_::Target::Qualified(q) = &to.argument
            && let types::typeof_::Target::Import(imp) = &q.qualification
        {
            assert_eq!(imp.loc.start, q.loc.start);
            assert!(imp.loc.end < q.loc.end);
        } else {
            panic!("expected typeof qualified Import");
        }
        if let stmt::StatementInner::TypeAlias { inner: ta, .. } = imp_prog.statements[2].deref()
            && let types::TypeInner::Function { inner: f, .. } = ta.right.deref()
            && let Some(rest) = &f.params.rest
        {
            assert!(matches!(
                rest.argument.param,
                types::function::ParamKind::Destructuring(_)
            ));
        } else {
            panic!("expected destructuring rest param in function type");
        }
        if let stmt::StatementInner::VariableDeclaration { inner: vd, .. } =
            imp_prog.statements[3].deref()
            && let Some(init) = &vd.declarations[0].init
            && let ast::expression::ExpressionInner::New { inner: n, .. } = init.deref()
        {
            assert!(n.arguments.is_none());
        } else {
            panic!("expected New without parens");
        }
        if let stmt::StatementInner::VariableDeclaration { inner: vd, .. } =
            imp_prog.statements[4].deref()
            && let Some(init) = &vd.declarations[0].init
            && let ast::expression::ExpressionInner::New { inner: n, .. } = init.deref()
        {
            let args = n.arguments.as_ref().expect("expected New with parens");
            assert_eq!(args.loc.end.column - args.loc.start.column, 2);
        } else {
            panic!("expected New with parens");
        }
        if let stmt::StatementInner::VariableDeclaration { inner: vd, .. } =
            imp_prog.statements[5].deref()
            && let Some(init) = &vd.declarations[0].init
            && let ast::expression::ExpressionInner::Match { inner: m, .. } = init.deref()
        {
            assert_eq!(
                m.match_keyword_loc.end.column - m.match_keyword_loc.start.column,
                5
            );
        } else {
            panic!("expected Match");
        }
        if let stmt::StatementInner::FunctionDeclaration { inner: f, .. } =
            imp_prog.statements[6].deref()
        {
            assert_eq!(f.sig_loc.end, f.params.loc.end);
        } else {
            panic!("expected FunctionDeclaration");
        }
        if let stmt::StatementInner::ExportDefaultDeclaration { inner: ed, .. } =
            imp_prog.statements[7].deref()
        {
            assert_eq!(ed.default.start.column, 7);
            assert_eq!(ed.default.end.column, 14);
        } else {
            panic!("expected ExportDefaultDeclaration");
        }
    }
}
