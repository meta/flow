/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Lowering of Flow `match` expressions and statements into stock `oxc_ast`,
//! mirroring `flow_parser::babel_adapter::match_lowering`.

use std::collections::HashSet;

use flow_oxc_ast::ast as flow_ast;
use flow_oxc_span::GetSpan;
use oxc_allocator::Box as ArenaBox;
use oxc_allocator::Vec as ArenaVec;
use oxc_ast::ast as oxc;
use oxc_span::Span;
use oxc_str::JSStr;
use oxc_str::Str;
use oxc_syntax::operator::BinaryOperator;
use oxc_syntax::operator::LogicalOperator;
use oxc_syntax::operator::UnaryOperator;

use crate::Lowerer;
use crate::LoweringError;
use crate::convert;

#[derive(Clone)]
enum PathStep<'b> {
    Ident(Span, String),
    StringKey(Span, JSStr<'b>),
    NumberKey(Span, f64),
    BigIntKey(Span, String),
    Index(Span, usize),
}

enum PatternBinding<'b> {
    Var {
        span: Span,
        kind: oxc::VariableDeclarationKind,
        name: String,
        path: Vec<PathStep<'b>>,
    },
    ArrayRest {
        span: Span,
        kind: oxc::VariableDeclarationKind,
        name: String,
        path: Vec<PathStep<'b>>,
        start_index: usize,
    },
    ObjectRest {
        span: Span,
        kind: oxc::VariableDeclarationKind,
        name: String,
        path: Vec<PathStep<'b>>,
        excluded_keys: Vec<PathStep<'b>>,
    },
}

#[derive(Default)]
struct EffectScan {
    has_await: bool,
    has_yield: bool,
}

impl EffectScan {
    fn scan_expr(&mut self, expr: &flow_ast::Expression<'_>) {
        match expr {
            flow_ast::Expression::AwaitExpression(a) => {
                self.has_await = true;
                self.scan_expr(&a.argument);
            }
            flow_ast::Expression::YieldExpression(y) => {
                self.has_yield = true;
                if let Some(arg) = &y.argument {
                    self.scan_expr(arg);
                }
            }
            // Do not descend into nested function/class boundaries where `await`/`yield`
            // belongs to the inner function rather than the match expression's IIFE.
            flow_ast::Expression::ArrowFunctionExpression(_)
            | flow_ast::Expression::FunctionExpression(_)
            | flow_ast::Expression::ClassExpression(_) => {}
            flow_ast::Expression::ArrayExpression(arr) => {
                for el in &arr.elements {
                    if let flow_ast::ArrayExpressionElement::SpreadElement(sp) = el {
                        self.scan_expr(&sp.argument);
                    } else if let Some(e) = el.as_expression() {
                        self.scan_expr(e);
                    }
                }
            }
            flow_ast::Expression::ObjectExpression(obj) => {
                for prop in &obj.properties {
                    match prop {
                        flow_ast::ObjectPropertyKind::ObjectProperty(p) => {
                            if let Some(k) = p.key.as_expression() {
                                self.scan_expr(k);
                            }
                            self.scan_expr(&p.value);
                        }
                        flow_ast::ObjectPropertyKind::MethodProperty(m) => {
                            if let Some(k) = m.key.as_expression() {
                                self.scan_expr(k);
                            }
                        }
                        flow_ast::ObjectPropertyKind::SpreadProperty(sp) => {
                            self.scan_expr(&sp.argument);
                        }
                    }
                }
            }
            flow_ast::Expression::AssignmentExpression(a) => {
                self.scan_expr(&a.right);
            }
            flow_ast::Expression::BinaryExpression(b) => {
                self.scan_expr(&b.left);
                self.scan_expr(&b.right);
            }
            flow_ast::Expression::LogicalExpression(l) => {
                self.scan_expr(&l.left);
                self.scan_expr(&l.right);
            }
            flow_ast::Expression::ConditionalExpression(c) => {
                self.scan_expr(&c.test);
                self.scan_expr(&c.consequent);
                self.scan_expr(&c.alternate);
            }
            flow_ast::Expression::CallExpression(c) => {
                self.scan_expr(&c.callee);
                for arg in &c.arguments {
                    if let flow_ast::Argument::SpreadElement(sp) = arg {
                        self.scan_expr(&sp.argument);
                    } else if let Some(e) = arg.as_expression() {
                        self.scan_expr(e);
                    }
                }
            }
            flow_ast::Expression::NewExpression(n) => {
                self.scan_expr(&n.callee);
                for arg in &n.arguments {
                    if let flow_ast::Argument::SpreadElement(sp) = arg {
                        self.scan_expr(&sp.argument);
                    } else if let Some(e) = arg.as_expression() {
                        self.scan_expr(e);
                    }
                }
            }
            flow_ast::Expression::ChainExpression(c) => match &c.expression {
                flow_ast::ChainElement::CallExpression(call) => {
                    self.scan_expr(&call.callee);
                    for arg in &call.arguments {
                        if let flow_ast::Argument::SpreadElement(sp) = arg {
                            self.scan_expr(&sp.argument);
                        } else if let Some(e) = arg.as_expression() {
                            self.scan_expr(e);
                        }
                    }
                }
                flow_ast::ChainElement::TSNonNullExpression(nn) => self.scan_expr(&nn.expression),
                flow_ast::ChainElement::ComputedMemberExpression(m) => {
                    self.scan_expr(&m.object);
                    self.scan_expr(&m.expression);
                }
                flow_ast::ChainElement::StaticMemberExpression(m) => self.scan_expr(&m.object),
                flow_ast::ChainElement::PrivateFieldExpression(p) => self.scan_expr(&p.object),
            },
            flow_ast::Expression::ComputedMemberExpression(m) => {
                self.scan_expr(&m.object);
                self.scan_expr(&m.expression);
            }
            flow_ast::Expression::StaticMemberExpression(m) => self.scan_expr(&m.object),
            flow_ast::Expression::PrivateFieldExpression(p) => self.scan_expr(&p.object),
            flow_ast::Expression::ParenthesizedExpression(p) => self.scan_expr(&p.expression),
            flow_ast::Expression::SequenceExpression(s) => {
                for e in &s.expressions {
                    self.scan_expr(e);
                }
            }
            flow_ast::Expression::TemplateLiteral(t) => {
                for e in &t.expressions {
                    self.scan_expr(e);
                }
            }
            flow_ast::Expression::TaggedTemplateExpression(t) => {
                self.scan_expr(&t.tag);
                for e in &t.quasi.expressions {
                    self.scan_expr(e);
                }
            }
            flow_ast::Expression::UnaryExpression(u) => self.scan_expr(&u.argument),
            flow_ast::Expression::PrivateInExpression(p) => self.scan_expr(&p.right),
            flow_ast::Expression::ImportExpression(i) => {
                self.scan_expr(&i.source);
                if let Some(o) = &i.options {
                    self.scan_expr(o);
                }
            }
            flow_ast::Expression::TSAsExpression(e) => self.scan_expr(&e.expression),
            flow_ast::Expression::TSSatisfiesExpression(e) => self.scan_expr(&e.expression),
            flow_ast::Expression::TSTypeAssertion(e) => self.scan_expr(&e.expression),
            flow_ast::Expression::TSNonNullExpression(e) => self.scan_expr(&e.expression),
            flow_ast::Expression::TSInstantiationExpression(e) => self.scan_expr(&e.expression),
            flow_ast::Expression::FlowTypeCastExpression(e) => self.scan_expr(&e.expression),
            flow_ast::Expression::FlowMatchExpression(m) => {
                self.scan_expr(&m.argument);
                for c in &m.cases {
                    if let Some(g) = &c.guard {
                        self.scan_expr(g);
                    }
                    self.scan_expr(&c.body);
                }
            }
            flow_ast::Expression::FlowRecordExpression(r) => {
                self.scan_expr(&r.constructor);
                for prop in &r.properties.properties {
                    if let flow_ast::ObjectPropertyKind::ObjectProperty(p) = prop {
                        self.scan_expr(&p.value);
                    } else if let flow_ast::ObjectPropertyKind::SpreadProperty(sp) = prop {
                        self.scan_expr(&sp.argument);
                    }
                }
            }
            flow_ast::Expression::JSXElement(el) => self.scan_jsx_element(el),
            flow_ast::Expression::JSXFragment(fr) => {
                for ch in &fr.children {
                    self.scan_jsx_child(ch);
                }
            }
            flow_ast::Expression::BooleanLiteral(_)
            | flow_ast::Expression::NullLiteral(_)
            | flow_ast::Expression::NumericLiteral(_)
            | flow_ast::Expression::BigIntLiteral(_)
            | flow_ast::Expression::RegExpLiteral(_)
            | flow_ast::Expression::StringLiteral(_)
            | flow_ast::Expression::Identifier(_)
            | flow_ast::Expression::ImportMeta(_)
            | flow_ast::Expression::NewTarget(_)
            | flow_ast::Expression::Super(_)
            | flow_ast::Expression::ThisExpression(_)
            | flow_ast::Expression::UpdateExpression(_)
            | flow_ast::Expression::V8IntrinsicExpression(_) => {}
        }
    }

    fn scan_jsx_element(&mut self, el: &flow_ast::JSXElement<'_>) {
        for attr in &el.opening_element.attributes {
            match attr {
                flow_ast::JSXAttributeItem::Attribute(a) => {
                    if let Some(v) = &a.value {
                        match v {
                            flow_ast::JSXAttributeValue::ExpressionContainer(ec) => {
                                if let Some(e) = ec.expression.as_expression() {
                                    self.scan_expr(e);
                                }
                            }
                            flow_ast::JSXAttributeValue::Element(e) => self.scan_jsx_element(e),
                            flow_ast::JSXAttributeValue::Fragment(f) => {
                                for ch in &f.children {
                                    self.scan_jsx_child(ch);
                                }
                            }
                            flow_ast::JSXAttributeValue::StringLiteral(_) => {}
                        }
                    }
                }
                flow_ast::JSXAttributeItem::SpreadAttribute(sp) => self.scan_expr(&sp.argument),
            }
        }
        for ch in &el.children {
            self.scan_jsx_child(ch);
        }
    }

    fn scan_jsx_child(&mut self, ch: &flow_ast::JSXChild<'_>) {
        match ch {
            flow_ast::JSXChild::ExpressionContainer(ec) => {
                if let Some(e) = ec.expression.as_expression() {
                    self.scan_expr(e);
                }
            }
            flow_ast::JSXChild::Element(e) => self.scan_jsx_element(e),
            flow_ast::JSXChild::Fragment(f) => {
                for inner in &f.children {
                    self.scan_jsx_child(inner);
                }
            }
            flow_ast::JSXChild::Spread(sp) => self.scan_expr(&sp.expression),
            flow_ast::JSXChild::Text(_) => {}
        }
    }
}

impl<'a, 'b> Lowerer<'a, 'b> {
    /// Lower `match (arg) { p1 => e1, p2 if (g) => e2 }` into an IIFE:
    /// `((_flow_match) => { if (...) { ...; return e1; } ...; throw new Error(...); })(arg)`,
    /// using `await (async (_flow_match) => { ... })(arg)` when any case guard/body uses `await`.
    pub fn lower_match_expression(
        &mut self,
        m: &flow_ast::FlowMatchExpression<'_>,
    ) -> oxc::Expression<'b> {
        let span = convert::convert_span(m.span);
        let mut effects = EffectScan::default();
        for case in &m.cases {
            if let Some(g) = &case.guard {
                effects.scan_expr(g);
            }
            effects.scan_expr(&case.body);
        }
        if effects.has_yield {
            self.record_error(LoweringError::syntax(
                span,
                "`yield` expressions are not supported inside a match expression.",
            ));
        }

        let arg = self.lower_expression(&m.argument);
        let disc_name = self.gen_id.fresh("match");

        let mut stmts = ArenaVec::with_capacity_in(m.cases.len() + 1, self);
        let mut has_unconditional = false;

        for case in &m.cases {
            let case_span = convert::convert_span(case.span);
            let mut conditions = Vec::new();
            let mut bindings = Vec::new();
            let mut seen_bindings = HashSet::new();
            self.analyze_match_pattern(
                &case.pattern,
                &disc_name,
                &[],
                &mut conditions,
                &mut bindings,
                &mut seen_bindings,
            );
            let is_unconditional = conditions.is_empty() && case.guard.is_none();
            let body_expr = self.lower_expression(&case.body);
            let ret_stmt = oxc::Statement::ReturnStatement(oxc::ReturnStatement::boxed(
                case_span,
                Some(body_expr),
                self,
            ));
            let guard = case.guard.as_ref().map(|g| self.lower_expression(g));
            let case_stmt = self
                .build_case_statement(case_span, &disc_name, conditions, bindings, guard, ret_stmt);
            stmts.push(case_stmt);
            if is_unconditional {
                has_unconditional = true;
                break;
            }
        }

        if !has_unconditional {
            stmts.push(self.make_no_match_throw(span));
        }

        let mut param_items = ArenaVec::with_capacity_in(1, self);
        param_items.push(oxc::FormalParameter::new(
            span,
            ArenaVec::new_in(self),
            convert::make_binding_pattern_ident(span, &disc_name, self),
            None,
            None,
            false,
            None,
            false,
            false,
            self,
        ));
        let params = oxc::FormalParameters::boxed(
            span,
            oxc::FormalParameterKind::ArrowFormalParameters,
            param_items,
            None,
            self,
        );
        let body = oxc::ArrowFunctionBody::FunctionBody(oxc::FunctionBody::boxed(
            span,
            ArenaVec::new_in(self),
            stmts,
            self,
        ));
        let arrow = oxc::Expression::ArrowFunctionExpression(oxc::ArrowFunctionExpression::boxed(
            span,
            effects.has_await,
            None,
            params,
            None,
            body,
            self,
        ));
        let callee = oxc::Expression::ParenthesizedExpression(oxc::ParenthesizedExpression::boxed(
            span, arrow, self,
        ));
        let mut call_args = ArenaVec::with_capacity_in(1, self);
        call_args.push(oxc::Argument::from(arg));
        let call = convert::make_call_expr(span, callee, call_args, self);
        if effects.has_await {
            oxc::Expression::AwaitExpression(oxc::AwaitExpression::boxed(span, call, self))
        } else {
            call
        }
    }

    /// Lower `match (arg) { p1 => { ... } p2 if (g) => { ... } }` into a labeled block:
    /// `_flow_match_lbl: { const _flow_match = arg; if (...) { ...; break _flow_match_lbl; } ...; throw new Error(...); }`.
    pub fn lower_match_statement_into(
        &mut self,
        m: &flow_ast::FlowMatchStatement<'_>,
        out: &mut ArenaVec<'b, oxc::Statement<'b>>,
    ) {
        let span = convert::convert_span(m.span);
        let arg = self.lower_expression(&m.argument);
        let disc_name = self.gen_id.fresh("match");
        let label_name = self.gen_id.fresh("match_lbl");

        let mut block_stmts = ArenaVec::with_capacity_in(m.cases.len() + 2, self);
        let disc_decl = self.make_const_decl(
            span,
            convert::make_binding_pattern_ident(span, &disc_name, self),
            arg,
        );
        block_stmts.push(oxc::Statement::VariableDeclaration(ArenaBox::new_in(
            disc_decl, self,
        )));

        let mut has_unconditional = false;
        for case in &m.cases {
            let case_span = convert::convert_span(case.span);
            let mut conditions = Vec::new();
            let mut bindings = Vec::new();
            let mut seen_bindings = HashSet::new();
            self.analyze_match_pattern(
                &case.pattern,
                &disc_name,
                &[],
                &mut conditions,
                &mut bindings,
                &mut seen_bindings,
            );
            let is_unconditional = conditions.is_empty() && case.guard.is_none();
            let mut arm_stmts = ArenaVec::new_in(self);
            self.lower_statement_into(&case.body, &mut arm_stmts);
            arm_stmts.push(oxc::Statement::BreakStatement(oxc::BreakStatement::boxed(
                case_span,
                Some(oxc::LabelIdentifier::new(
                    case_span,
                    oxc_str::Ident::from_str_in(&label_name, self),
                    self,
                )),
                self,
            )));
            let arm_block = oxc::Statement::BlockStatement(oxc::BlockStatement::boxed(
                case_span, arm_stmts, self,
            ));
            let guard = case.guard.as_ref().map(|g| self.lower_expression(g));
            let case_stmt = self.build_case_statement(
                case_span, &disc_name, conditions, bindings, guard, arm_block,
            );
            block_stmts.push(case_stmt);
            if is_unconditional {
                has_unconditional = true;
                break;
            }
        }

        if !has_unconditional {
            block_stmts.push(self.make_no_match_throw(span));
        }

        let block =
            oxc::Statement::BlockStatement(oxc::BlockStatement::boxed(span, block_stmts, self));
        out.push(oxc::Statement::LabeledStatement(
            oxc::LabeledStatement::boxed(
                span,
                oxc::LabelIdentifier::new(
                    span,
                    oxc_str::Ident::from_str_in(&label_name, self),
                    self,
                ),
                block,
                self,
            ),
        ));
    }

    fn build_case_statement(
        &mut self,
        span: Span,
        disc_name: &str,
        conditions: Vec<oxc::Expression<'b>>,
        bindings: Vec<PatternBinding<'b>>,
        guard: Option<oxc::Expression<'b>>,
        action: oxc::Statement<'b>,
    ) -> oxc::Statement<'b> {
        let inner = match guard {
            Some(guard_expr) => oxc::Statement::IfStatement(oxc::IfStatement::boxed(
                span, guard_expr, action, None, self,
            )),
            None => action,
        };

        let body = if bindings.is_empty() {
            inner
        } else {
            let mut stmts = ArenaVec::with_capacity_in(bindings.len() + 1, self);
            for b in bindings {
                stmts.push(self.emit_pattern_binding(disc_name, b));
            }
            stmts.push(inner);
            oxc::Statement::BlockStatement(oxc::BlockStatement::boxed(span, stmts, self))
        };

        match self.combine_logical(span, LogicalOperator::And, conditions) {
            Some(test) => {
                oxc::Statement::IfStatement(oxc::IfStatement::boxed(span, test, body, None, self))
            }
            None => body,
        }
    }

    fn validate_and_record_binding(
        &mut self,
        span: Span,
        kind: flow_ast::VariableDeclarationKind,
        name: &str,
        seen_bindings: &mut HashSet<String>,
    ) -> Option<oxc::VariableDeclarationKind> {
        if kind == flow_ast::VariableDeclarationKind::Var {
            self.record_error(LoweringError::syntax(
                span,
                "`var` bindings are not allowed in match patterns.",
            ));
            return None;
        }
        if !seen_bindings.insert(name.to_owned()) {
            self.record_error(LoweringError::syntax(
                span,
                format!("Duplicate binding `{name}` in match pattern."),
            ));
            return None;
        }
        Some(convert::convert_variable_kind(kind))
    }

    fn analyze_match_pattern(
        &mut self,
        pat: &flow_ast::FlowMatchPattern<'_>,
        disc_name: &str,
        path: &[PathStep<'b>],
        conditions: &mut Vec<oxc::Expression<'b>>,
        bindings: &mut Vec<PatternBinding<'b>>,
        seen_bindings: &mut HashSet<String>,
    ) {
        match pat {
            flow_ast::FlowMatchPattern::Wildcard(_) => {}
            flow_ast::FlowMatchPattern::NumericLiteral(n) => {
                let span = convert::convert_span(n.span);
                let rhs = oxc::Expression::NumericLiteral(ArenaBox::new_in(
                    convert::convert_numeric_literal(n, self),
                    self,
                ));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::BigIntLiteral(b) => {
                let span = convert::convert_span(b.span);
                let rhs = oxc::Expression::BigIntLiteral(ArenaBox::new_in(
                    convert::convert_bigint_literal(b, self),
                    self,
                ));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::StringLiteral(s) => {
                let span = convert::convert_span(s.span);
                let rhs = oxc::Expression::StringLiteral(ArenaBox::new_in(
                    convert::convert_string_literal(s, self),
                    self,
                ));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::BooleanLiteral(b) => {
                let span = convert::convert_span(b.span);
                let rhs = oxc::Expression::BooleanLiteral(ArenaBox::new_in(
                    convert::convert_boolean_literal(b, self),
                    self,
                ));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::NullLiteral(n) => {
                let span = convert::convert_span(n.span);
                let rhs = oxc::Expression::NullLiteral(ArenaBox::new_in(
                    convert::convert_null_literal(n, self),
                    self,
                ));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::UnaryExpression(u) => {
                let span = convert::convert_span(u.span);
                if matches!(
                    u.operator,
                    flow_oxc_syntax::operator::UnaryOperator::UnaryNegation
                        | flow_oxc_syntax::operator::UnaryOperator::UnaryPlus
                ) && let flow_ast::Expression::NumericLiteral(n) = &u.argument
                    && n.value == 0.0
                {
                    self.record_error(LoweringError::syntax(
                        span,
                        "Unary zero (`-0` / `+0`) is not supported in match patterns.",
                    ));
                    return;
                }
                let arg = self.lower_expression(&u.argument);
                let rhs = oxc::Expression::UnaryExpression(oxc::UnaryExpression::boxed(
                    span,
                    convert::convert_unary_op(u.operator),
                    arg,
                    self,
                ));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::Identifier(id) => {
                let span = convert::convert_span(id.span);
                self.gen_id.add_usage(id.name.as_str());
                if id.name == "NaN" {
                    let target = self.build_path_expr(span, disc_name, path);
                    let number_id = convert::make_identifier_expr(span, "Number", self);
                    let callee = convert::make_static_member_expr(span, number_id, "isNaN", self);
                    let mut args = ArenaVec::with_capacity_in(1, self);
                    args.push(oxc::Argument::from(target));
                    conditions.push(convert::make_call_expr(span, callee, args, self));
                } else {
                    let rhs = oxc::Expression::Identifier(ArenaBox::new_in(
                        convert::convert_identifier_reference(id, self),
                        self,
                    ));
                    conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
                }
            }
            flow_ast::FlowMatchPattern::StaticMemberExpression(m) => {
                let span = convert::convert_span(m.span);
                let lowered = self.lower_static_member(m);
                let rhs = oxc::Expression::StaticMemberExpression(ArenaBox::new_in(lowered, self));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::ComputedMemberExpression(m) => {
                let span = convert::convert_span(m.span);
                let lowered = self.lower_computed_member(m);
                let rhs =
                    oxc::Expression::ComputedMemberExpression(ArenaBox::new_in(lowered, self));
                conditions.push(self.make_strict_eq(span, disc_name, path, rhs));
            }
            flow_ast::FlowMatchPattern::Binding(b) => {
                let span = convert::convert_span(b.span);
                self.gen_id.add_usage(b.id.name.as_str());
                if let Some(kind) = self.validate_and_record_binding(
                    span,
                    b.kind,
                    b.id.name.as_str(),
                    seen_bindings,
                ) {
                    bindings.push(PatternBinding::Var {
                        span,
                        kind,
                        name: b.id.name.as_str().to_owned(),
                        path: path.to_vec(),
                    });
                }
            }
            flow_ast::FlowMatchPattern::Object(obj) => {
                let span = convert::convert_span(obj.span);
                // `(typeof v === "object" && v !== null) || typeof v === "function"`
                let v1 = self.build_path_expr(span, disc_name, path);
                let typeof_v1 = oxc::Expression::UnaryExpression(oxc::UnaryExpression::boxed(
                    span,
                    UnaryOperator::Typeof,
                    v1,
                    self,
                ));
                let is_obj = oxc::Expression::BinaryExpression(oxc::BinaryExpression::boxed(
                    span,
                    typeof_v1,
                    BinaryOperator::StrictEquality,
                    convert::make_string_literal_expr(span, "object", self),
                    self,
                ));
                let v2 = self.build_path_expr(span, disc_name, path);
                let not_null = oxc::Expression::BinaryExpression(oxc::BinaryExpression::boxed(
                    span,
                    v2,
                    BinaryOperator::StrictInequality,
                    oxc::Expression::NullLiteral(oxc::NullLiteral::boxed(span, self)),
                    self,
                ));
                let obj_not_null =
                    oxc::Expression::LogicalExpression(oxc::LogicalExpression::boxed(
                        span,
                        is_obj,
                        LogicalOperator::And,
                        not_null,
                        self,
                    ));
                let v3 = self.build_path_expr(span, disc_name, path);
                let typeof_v3 = oxc::Expression::UnaryExpression(oxc::UnaryExpression::boxed(
                    span,
                    UnaryOperator::Typeof,
                    v3,
                    self,
                ));
                let is_fn = oxc::Expression::BinaryExpression(oxc::BinaryExpression::boxed(
                    span,
                    typeof_v3,
                    BinaryOperator::StrictEquality,
                    convert::make_string_literal_expr(span, "function", self),
                    self,
                ));
                let is_obj_or_fn =
                    oxc::Expression::LogicalExpression(oxc::LogicalExpression::boxed(
                        span,
                        obj_not_null,
                        LogicalOperator::Or,
                        is_fn,
                        self,
                    ));
                conditions.push(is_obj_or_fn);
                self.analyze_object_pattern_properties(
                    obj,
                    disc_name,
                    path,
                    conditions,
                    bindings,
                    seen_bindings,
                );
            }
            flow_ast::FlowMatchPattern::Instance(inst) => {
                let span = convert::convert_span(inst.span);
                let target = self.build_path_expr(span, disc_name, path);
                let ctor = self.lower_expression(&inst.constructor);
                conditions.push(oxc::Expression::BinaryExpression(
                    oxc::BinaryExpression::boxed(
                        span,
                        target,
                        BinaryOperator::Instanceof,
                        ctor,
                        self,
                    ),
                ));
                self.analyze_object_pattern_properties(
                    &inst.properties,
                    disc_name,
                    path,
                    conditions,
                    bindings,
                    seen_bindings,
                );
            }
            flow_ast::FlowMatchPattern::Array(arr) => {
                let span = convert::convert_span(arr.span);
                // `Array.isArray(v)`
                let v1 = self.build_path_expr(span, disc_name, path);
                let arr_id = convert::make_identifier_expr(span, "Array", self);
                let is_array = convert::make_static_member_expr(span, arr_id, "isArray", self);
                let mut args = ArenaVec::with_capacity_in(1, self);
                args.push(oxc::Argument::from(v1));
                conditions.push(convert::make_call_expr(span, is_array, args, self));

                // `v.length === N` (or `>= N` when rest is present)
                let v2 = self.build_path_expr(span, disc_name, path);
                let len_expr = convert::make_static_member_expr(span, v2, "length", self);
                let op = if arr.rest.is_some() {
                    BinaryOperator::GreaterEqualThan
                } else {
                    BinaryOperator::StrictEquality
                };
                let n = arr.elements.len() as f64;
                let n_lit = oxc::Expression::NumericLiteral(oxc::NumericLiteral::boxed(
                    Span::default(),
                    n,
                    None,
                    self,
                ));
                conditions.push(oxc::Expression::BinaryExpression(
                    oxc::BinaryExpression::boxed(span, len_expr, op, n_lit, self),
                ));

                for (i, el) in arr.elements.iter().enumerate() {
                    let mut child_path = path.to_vec();
                    child_path.push(PathStep::Index(convert::convert_span(el.span()), i));
                    self.analyze_match_pattern(
                        el,
                        disc_name,
                        &child_path,
                        conditions,
                        bindings,
                        seen_bindings,
                    );
                }

                if let Some(rest) = arr.rest.as_deref()
                    && let Some(arg) = rest.argument.as_deref()
                {
                    let arg_span = convert::convert_span(arg.span);
                    self.gen_id.add_usage(arg.id.name.as_str());
                    if let Some(kind) = self.validate_and_record_binding(
                        arg_span,
                        arg.kind,
                        arg.id.name.as_str(),
                        seen_bindings,
                    ) {
                        bindings.push(PatternBinding::ArrayRest {
                            span: arg_span,
                            kind,
                            name: arg.id.name.as_str().to_owned(),
                            path: path.to_vec(),
                            start_index: arr.elements.len(),
                        });
                    }
                }
            }
            flow_ast::FlowMatchPattern::Or(or) => {
                let span = convert::convert_span(or.span);
                let mut branch_exprs = Vec::with_capacity(or.patterns.len());
                let mut any_unconditional = false;
                for sub in &or.patterns {
                    let mut sub_conds = Vec::new();
                    let mut sub_bindings = Vec::new();
                    let mut sub_seen = HashSet::new();
                    self.analyze_match_pattern(
                        sub,
                        disc_name,
                        path,
                        &mut sub_conds,
                        &mut sub_bindings,
                        &mut sub_seen,
                    );
                    if !sub_bindings.is_empty() {
                        self.record_error(LoweringError::syntax(
                            convert::convert_span(sub.span()),
                            "Bindings are not allowed inside `or` match patterns.",
                        ));
                    }
                    match self.combine_logical(span, LogicalOperator::And, sub_conds) {
                        Some(expr) => branch_exprs.push(expr),
                        None => any_unconditional = true,
                    }
                }
                if !any_unconditional
                    && let Some(or_expr) =
                        self.combine_logical(span, LogicalOperator::Or, branch_exprs)
                {
                    conditions.push(or_expr);
                }
            }
            flow_ast::FlowMatchPattern::As(as_pat) => {
                self.analyze_match_pattern(
                    &as_pat.pattern,
                    disc_name,
                    path,
                    conditions,
                    bindings,
                    seen_bindings,
                );
                let span = convert::convert_span(as_pat.span);
                self.gen_id.add_usage(as_pat.id.name.as_str());
                let raw_kind = as_pat
                    .kind
                    .unwrap_or(flow_ast::VariableDeclarationKind::Const);
                if let Some(kind) = self.validate_and_record_binding(
                    span,
                    raw_kind,
                    as_pat.id.name.as_str(),
                    seen_bindings,
                ) {
                    bindings.push(PatternBinding::Var {
                        span,
                        kind,
                        name: as_pat.id.name.as_str().to_owned(),
                        path: path.to_vec(),
                    });
                }
            }
        }
    }

    fn analyze_object_pattern_properties(
        &mut self,
        obj: &flow_ast::FlowMatchObjectPattern<'_>,
        disc_name: &str,
        path: &[PathStep<'b>],
        conditions: &mut Vec<oxc::Expression<'b>>,
        bindings: &mut Vec<PatternBinding<'b>>,
        seen_bindings: &mut HashSet<String>,
    ) {
        let mut excluded_keys = Vec::with_capacity(obj.properties.len());
        for prop in &obj.properties {
            let prop_span = convert::convert_span(prop.span);
            let step = self.match_property_key_to_step(&prop.key);
            let key_expr = match &step {
                PathStep::Ident(_, s) => convert::make_string_literal_expr(prop_span, s, self),
                PathStep::StringKey(_, js) => convert::make_js_string_literal_expr(*js, self),
                PathStep::NumberKey(_, num) => oxc::Expression::NumericLiteral(
                    oxc::NumericLiteral::boxed(Span::default(), *num, None, self),
                ),
                PathStep::BigIntKey(_, val) => {
                    oxc::Expression::BigIntLiteral(oxc::BigIntLiteral::boxed(
                        Span::default(),
                        Str::from_str_in(val, self),
                        None,
                        self,
                    ))
                }
                PathStep::Index(_, i) => oxc::Expression::NumericLiteral(
                    oxc::NumericLiteral::boxed(Span::default(), *i as f64, None, self),
                ),
            };
            // `<key> in v`
            let target = self.build_path_expr(prop_span, disc_name, path);
            conditions.push(oxc::Expression::BinaryExpression(
                oxc::BinaryExpression::boxed(prop_span, key_expr, BinaryOperator::In, target, self),
            ));
            excluded_keys.push(step.clone());
            let mut child_path = path.to_vec();
            child_path.push(step);
            self.analyze_match_pattern(
                &prop.pattern,
                disc_name,
                &child_path,
                conditions,
                bindings,
                seen_bindings,
            );
        }

        if let Some(rest) = obj.rest.as_deref()
            && let Some(arg) = rest.argument.as_deref()
        {
            let arg_span = convert::convert_span(arg.span);
            self.gen_id.add_usage(arg.id.name.as_str());
            if let Some(kind) = self.validate_and_record_binding(
                arg_span,
                arg.kind,
                arg.id.name.as_str(),
                seen_bindings,
            ) {
                bindings.push(PatternBinding::ObjectRest {
                    span: arg_span,
                    kind,
                    name: arg.id.name.as_str().to_owned(),
                    path: path.to_vec(),
                    excluded_keys,
                });
            }
        }
    }

    fn emit_pattern_binding(
        &mut self,
        disc_name: &str,
        binding: PatternBinding<'b>,
    ) -> oxc::Statement<'b> {
        match binding {
            PatternBinding::Var {
                span,
                kind,
                name,
                path,
            } => {
                let init = self.build_path_expr(span, disc_name, &path);
                let id = convert::make_binding_pattern_ident(span, &name, self);
                let mut decls = ArenaVec::with_capacity_in(1, self);
                decls.push(oxc::VariableDeclarator::new(
                    span,
                    id,
                    None,
                    Some(init),
                    false,
                    self,
                ));
                oxc::Statement::VariableDeclaration(oxc::VariableDeclaration::boxed(
                    span, kind, decls, false, self,
                ))
            }
            PatternBinding::ArrayRest {
                span,
                kind,
                name,
                path,
                start_index,
            } => {
                let target = self.build_path_expr(span, disc_name, &path);
                let callee = convert::make_static_member_expr(span, target, "slice", self);
                let mut args = ArenaVec::with_capacity_in(1, self);
                args.push(oxc::Argument::from(oxc::Expression::NumericLiteral(
                    oxc::NumericLiteral::boxed(Span::default(), start_index as f64, None, self),
                )));
                let init = convert::make_call_expr(span, callee, args, self);
                let id = convert::make_binding_pattern_ident(span, &name, self);
                let mut decls = ArenaVec::with_capacity_in(1, self);
                decls.push(oxc::VariableDeclarator::new(
                    span,
                    id,
                    None,
                    Some(init),
                    false,
                    self,
                ));
                oxc::Statement::VariableDeclaration(oxc::VariableDeclaration::boxed(
                    span, kind, decls, false, self,
                ))
            }
            PatternBinding::ObjectRest {
                span,
                kind,
                name,
                path,
                excluded_keys,
            } => {
                let init = self.build_path_expr(span, disc_name, &path);
                let mut props = ArenaVec::with_capacity_in(excluded_keys.len(), self);
                for key in excluded_keys {
                    let omit_name = self.gen_id.fresh("omit");
                    let (k_span, prop_key) = match key {
                        PathStep::Ident(s, name) => (
                            s,
                            oxc::PropertyKey::StaticIdentifier(ArenaBox::new_in(
                                convert::make_identifier_name(s, &name, self),
                                self,
                            )),
                        ),
                        PathStep::StringKey(s, val) => (
                            s,
                            oxc::PropertyKey::StaticStringLiteral(ArenaBox::new_in(
                                convert::make_js_string_literal(val, self),
                                self,
                            )),
                        ),
                        PathStep::NumberKey(s, num) => (
                            s,
                            oxc::PropertyKey::StaticNumericLiteral(oxc::NumericLiteral::boxed(
                                Span::default(),
                                num,
                                None,
                                self,
                            )),
                        ),
                        PathStep::BigIntKey(s, val) => (
                            s,
                            oxc::PropertyKey::StaticBigIntLiteral(oxc::BigIntLiteral::boxed(
                                Span::default(),
                                Str::from_str_in(&val, self),
                                None,
                                self,
                            )),
                        ),
                        PathStep::Index(s, idx) => (
                            s,
                            oxc::PropertyKey::StaticNumericLiteral(oxc::NumericLiteral::boxed(
                                Span::default(),
                                idx as f64,
                                None,
                                self,
                            )),
                        ),
                    };
                    props.push(oxc::BindingProperty::new(
                        k_span,
                        prop_key,
                        convert::make_binding_pattern_ident(k_span, &omit_name, self),
                        false,
                        self,
                    ));
                }
                let rest = Some(oxc::BindingRestElement::boxed(
                    span,
                    convert::make_binding_pattern_ident(span, &name, self),
                    self,
                ));
                let pat = oxc::BindingPattern::ObjectPattern(oxc::ObjectPattern::boxed(
                    span, props, rest, self,
                ));
                let mut decls = ArenaVec::with_capacity_in(1, self);
                decls.push(oxc::VariableDeclarator::new(
                    span,
                    pat,
                    None,
                    Some(init),
                    false,
                    self,
                ));
                oxc::Statement::VariableDeclaration(oxc::VariableDeclaration::boxed(
                    span, kind, decls, false, self,
                ))
            }
        }
    }

    fn build_path_expr(
        &self,
        span: Span,
        disc_name: &str,
        path: &[PathStep<'b>],
    ) -> oxc::Expression<'b> {
        let mut expr = convert::make_identifier_expr(span, disc_name, self);
        for step in path {
            expr = match step {
                PathStep::Ident(s, name) => convert::make_static_member_expr(*s, expr, name, self),
                PathStep::StringKey(s, val) => {
                    oxc::Expression::ComputedMemberExpression(oxc::ComputedMemberExpression::boxed(
                        *s,
                        expr,
                        convert::make_js_string_literal_expr(*val, self),
                        false,
                        self,
                    ))
                }
                PathStep::NumberKey(s, num) => {
                    oxc::Expression::ComputedMemberExpression(oxc::ComputedMemberExpression::boxed(
                        *s,
                        expr,
                        oxc::Expression::NumericLiteral(oxc::NumericLiteral::boxed(
                            Span::default(),
                            *num,
                            None,
                            self,
                        )),
                        false,
                        self,
                    ))
                }
                PathStep::BigIntKey(s, val) => {
                    oxc::Expression::ComputedMemberExpression(oxc::ComputedMemberExpression::boxed(
                        *s,
                        expr,
                        oxc::Expression::BigIntLiteral(oxc::BigIntLiteral::boxed(
                            Span::default(),
                            Str::from_str_in(val, self),
                            None,
                            self,
                        )),
                        false,
                        self,
                    ))
                }
                PathStep::Index(s, idx) => {
                    oxc::Expression::ComputedMemberExpression(oxc::ComputedMemberExpression::boxed(
                        *s,
                        expr,
                        oxc::Expression::NumericLiteral(oxc::NumericLiteral::boxed(
                            Span::default(),
                            *idx as f64,
                            None,
                            self,
                        )),
                        false,
                        self,
                    ))
                }
            };
        }
        expr
    }

    fn make_strict_eq(
        &self,
        span: Span,
        disc_name: &str,
        path: &[PathStep<'b>],
        rhs: oxc::Expression<'b>,
    ) -> oxc::Expression<'b> {
        let lhs = self.build_path_expr(span, disc_name, path);
        oxc::Expression::BinaryExpression(oxc::BinaryExpression::boxed(
            span,
            lhs,
            BinaryOperator::StrictEquality,
            rhs,
            self,
        ))
    }

    fn combine_logical(
        &self,
        span: Span,
        op: LogicalOperator,
        exprs: Vec<oxc::Expression<'b>>,
    ) -> Option<oxc::Expression<'b>> {
        let mut iter = exprs.into_iter();
        let mut acc = iter.next()?;
        for next in iter {
            acc = oxc::Expression::LogicalExpression(oxc::LogicalExpression::boxed(
                span, acc, op, next, self,
            ));
        }
        Some(acc)
    }

    fn make_no_match_throw(&self, span: Span) -> oxc::Statement<'b> {
        let mut args = ArenaVec::with_capacity_in(1, self);
        args.push(oxc::Argument::from(convert::make_string_literal_expr(
            span,
            "Flow: No match found for expression.",
            self,
        )));
        let err = oxc::Expression::NewExpression(oxc::NewExpression::boxed(
            span,
            convert::make_identifier_expr(span, "Error", self),
            None,
            args,
            self,
        ));
        oxc::Statement::ThrowStatement(oxc::ThrowStatement::boxed(span, err, self))
    }

    fn match_property_key_to_step(&self, key: &flow_ast::PropertyKey<'_>) -> PathStep<'b> {
        let span = convert::convert_span(key.span());
        match key {
            flow_ast::PropertyKey::StaticIdentifier(id) => {
                PathStep::Ident(span, id.name.as_str().to_owned())
            }
            flow_ast::PropertyKey::StaticStringLiteral(s) => {
                PathStep::StringKey(span, convert::convert_js_str(s.value, self))
            }
            flow_ast::PropertyKey::StaticNumericLiteral(n) => PathStep::NumberKey(span, n.value),
            flow_ast::PropertyKey::StaticBigIntLiteral(b) => {
                PathStep::BigIntKey(span, b.value.as_str().to_owned())
            }
            _ => PathStep::StringKey(span, JSStr::from_str_in("", self)),
        }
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

    use crate::LoweringOptions;
    use crate::lower_program;

    fn try_lower<'b>(
        alloc: &'b Allocator,
        src: &str,
    ) -> Result<crate::LoweredProgram<'b>, crate::LoweringError> {
        let flow_alloc = FlowAllocator::new();
        let st = FlowSourceType::mjs().with_flow(true).with_jsx(true);
        let parsed = FlowParser::new(&flow_alloc, src, st).parse();
        assert!(parsed.diagnostics.is_empty(), "{:?}", parsed.diagnostics);
        lower_program(alloc, &parsed.program, &LoweringOptions::default())
    }

    #[test]
    fn lowers_match_expression_and_statement_with_all_pattern_kinds() {
        let src = r#"
function classify(x: any, Ctor: any): any {
    const label = match (x) {
        1 | 2 => 'small',
        -1 => 'neg',
        NaN => 'nan',
        null => 'null',
        true => 'true',
        Ctor { kind: 'ok', const val, ...const rest } if (val > 0) => [val, rest],
        { 0x10: const hexVal, ...const hexRest } => [hexVal, hexRest],
        [const head, ...const tail] as whole => [head, tail, whole],
        _ => 'other',
    };

    match (x) {
        { a: 'x', const b } if (b > 1) => { return b; }
        const fallback => { return fallback; }
    }

    return label;
}
"#;
        let alloc = Allocator::new();
        let lowered = try_lower(&alloc, src).expect("lowering succeeds");

        match &lowered.program.body[0] {
            oxc::Statement::FunctionDeclaration(f) => {
                let body = f.body.as_ref().expect("body");
                assert_eq!(body.statements.len(), 3);
                assert!(matches!(
                    &body.statements[0],
                    oxc::Statement::VariableDeclaration(vd)
                        if matches!(vd.declarations[0].init.as_ref(), Some(oxc::Expression::CallExpression(_)))
                ));
                assert!(matches!(
                    body.statements[1],
                    oxc::Statement::LabeledStatement(_)
                ));
            }
            other => panic!("expected FunctionDeclaration, got {other:?}"),
        }

        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(
            sem.diagnostics.is_empty(),
            "stock oxc_semantic reported errors: {:?}",
            sem.diagnostics
        );
    }

    #[test]
    fn lowers_async_match_expression_and_non_exhaustive_match_statement_and_rejects_invalid_patterns()
     {
        let alloc = Allocator::new();

        // `await` inside match expression wraps in `await (async (_flow_match) => ...)(arg)`
        let async_src = r#"
async function f(x: any, g: any): Promise<any> {
    return match (x) {
        1 => await g(),
        _ => 0,
    };
}
"#;
        let lowered = try_lower(&alloc, async_src).expect("async match lowers");
        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(sem.diagnostics.is_empty(), "{:?}", sem.diagnostics);
        if let oxc::Statement::FunctionDeclaration(f) = &lowered.program.body[0]
            && let oxc::Statement::ReturnStatement(ret) =
                &f.body.as_ref().expect("body").statements[0]
        {
            assert!(matches!(
                ret.argument.as_ref(),
                Some(oxc::Expression::AwaitExpression(_))
            ));
        } else {
            panic!("expected async return await");
        }

        // Non-exhaustive match statement emits a trailing ThrowStatement
        let non_exh = "function f(x: any) { match (x) { 1 => { x; } } }";
        let lowered = try_lower(&alloc, non_exh).expect("non-exhaustive match lowers");
        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(sem.diagnostics.is_empty(), "{:?}", sem.diagnostics);
        if let oxc::Statement::FunctionDeclaration(f) = &lowered.program.body[0]
            && let oxc::Statement::LabeledStatement(lbl) =
                &f.body.as_ref().expect("body").statements[0]
            && let oxc::Statement::BlockStatement(blk) = &lbl.body
        {
            assert!(matches!(
                blk.body.last(),
                Some(oxc::Statement::ThrowStatement(_))
            ));
        } else {
            panic!("expected labeled block with trailing throw");
        }

        // Colliding `_flow_match` and `_flow_match_lbl` names never fail semantic validation
        let collision = r#"
function f(x: any) {
    const _flow_match = 99;
    const r = match (x) {
        const _flow_match => _flow_match,
    };
    match (x) {
        1 => { _flow_match_lbl: while (true) break _flow_match_lbl; }
        _ => {}
    }
    return [r, _flow_match];
}
"#;
        let lowered = try_lower(&alloc, collision).expect("collision lowers");
        let sem = SemanticBuilder::new().build(&lowered.program);
        assert!(sem.diagnostics.is_empty(), "{:?}", sem.diagnostics);

        // Bindings inside Or patterns, duplicate bindings, `var` bindings, `-0`, and `yield` are rejected
        assert!(try_lower(&alloc, "match (x) { 1 | const v => v }").is_err());
        assert!(try_lower(&alloc, "match (x) { [const a, const a] => a }").is_err());
        assert!(try_lower(&alloc, "match (x) { var a => a }").is_err());
        assert!(try_lower(&alloc, "match (x) { -0 => 1, _ => 2 }").is_err());
        assert!(
            try_lower(
                &alloc,
                "function* g(x: any) { return match (x) { 1 => yield 1, _ => 0 }; }"
            )
            .is_err()
        );
    }
}
