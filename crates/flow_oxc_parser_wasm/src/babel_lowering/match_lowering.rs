/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Rust lowering of Flow `match` expressions and statements directly on `flow_oxc_ast`.
//!
//! Mirrors `crates/flow_parser/src/babel_adapter/match_lowering.rs`:
//! - Simple scrutinees with no bindings lower to `ConditionalExpression` chains.
//! - Complex scrutinees or binding patterns lower to arrow IIFEs (`match` expressions)
//!   or labeled blocks (`match` statements) using `$$gen$m*` identifiers.
//! - Enforces all semantic rejections (duplicate bindings, `var` bindings, bindings in
//!   `or` patterns, `as` directly on bindings, `±0` unary patterns, duplicate object
//!   keys, non-block match statement bodies).

use std::collections::HashSet;

use flow_oxc_allocator::Allocator;
use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_allocator::CloneIn;
use flow_oxc_allocator::GetAllocator;
use flow_oxc_allocator::TakeIn;
use flow_oxc_ast::ast::*;
use flow_oxc_ast::builder::AstBuilder;
use flow_oxc_span::GetSpan;
use flow_oxc_span::Span;
use flow_oxc_str::Ident;
use flow_oxc_str::JSStr;
use flow_oxc_str::Str;
use flow_oxc_syntax::operator::BinaryOperator;
use flow_oxc_syntax::operator::LogicalOperator;
use flow_oxc_syntax::operator::UnaryOperator;

use super::BabelLoweringError;
use super::visit::MutVisitor;
use super::visit::walk_expression;
use super::visit::walk_statement;

/// Format a finite JS `number` matching ECMAScript `Number::toString(10)` for
/// object property key names (notably exponential notation at `|n| >= 1e21` or `< 1e-6`).
fn format_js_number(val: f64) -> String {
    if val == 0.0 {
        return "0".to_string();
    }
    let abs = val.abs();
    if abs.is_finite() && (abs >= 1e21 || abs < 1e-6) {
        let formatted = format!("{val:e}");
        if let Some((mantissa, exp_str)) = formatted.split_once('e') {
            if exp_str.starts_with('-') {
                return format!("{mantissa}e{exp_str}");
            }
            return format!("{mantissa}e+{exp_str}");
        }
        return formatted;
    }
    val.to_string()
}

#[derive(Clone)]
enum MatchKey<'a> {
    Identifier(Span, Ident<'a>),
    String(Span, JSStr<'a>, Option<Str<'a>>),
    Number(Span, f64, Option<Str<'a>>),
    BigInt(Span, Str<'a>, Option<Str<'a>>),
}

impl<'a> MatchKey<'a> {
    fn to_js_str(&self, ast: &AstBuilder<'a>) -> JSStr<'a> {
        match self {
            Self::Identifier(_, name) => JSStr::from_str_in(name.as_str(), ast),
            Self::String(_, val, _) => *val,
            Self::Number(_, val, _) => JSStr::from_str_in(&format_js_number(*val), ast),
            Self::BigInt(_, value, _) => JSStr::from_str_in(value.as_str(), ast),
        }
    }

    fn display_name(&self) -> String {
        match self {
            Self::Identifier(_, name) => name.as_str().to_string(),
            Self::String(_, val, _) => val.display().to_string(),
            Self::Number(_, val, _) => format_js_number(*val),
            Self::BigInt(_, value, _) => value.as_str().to_string(),
        }
    }

    fn to_expression(&self, ast: &AstBuilder<'a>) -> Expression<'a> {
        match self {
            Self::Identifier(span, name) => Expression::new_identifier(*span, *name, ast),
            Self::String(span, val, raw) => Expression::new_string_literal(*span, *val, *raw, ast),
            Self::Number(span, val, raw) => Expression::new_numeric_literal(*span, *val, *raw, ast),
            Self::BigInt(span, value, raw) => {
                Expression::new_big_int_literal(*span, *value, *raw, ast)
            }
        }
    }
}

enum Condition<'a> {
    Eq {
        key: Vec<MatchKey<'a>>,
        arg: Expression<'a>,
    },
    IsNan {
        key: Vec<MatchKey<'a>>,
    },
    Array {
        key: Vec<MatchKey<'a>>,
        length: usize,
        at_least: bool,
    },
    Object {
        key: Vec<MatchKey<'a>>,
    },
    InstanceOf {
        key: Vec<MatchKey<'a>>,
        constructor: Expression<'a>,
    },
    PropExists {
        key: Vec<MatchKey<'a>>,
        name: JSStr<'a>,
    },
    Or(Vec<Vec<Condition<'a>>>),
}

enum MatchBinding<'a> {
    Id {
        key: Vec<MatchKey<'a>>,
        kind: VariableDeclarationKind,
        id: BindingIdentifier<'a>,
    },
    ArrayRest {
        key: Vec<MatchKey<'a>>,
        kind: VariableDeclarationKind,
        id: BindingIdentifier<'a>,
        exclude: usize,
    },
    ObjectRest {
        key: Vec<MatchKey<'a>>,
        kind: VariableDeclarationKind,
        id: BindingIdentifier<'a>,
        exclude: Vec<MatchKey<'a>>,
    },
}

struct CaseAnalysis<'a, B> {
    conditions: Vec<Condition<'a>>,
    bindings: Vec<MatchBinding<'a>>,
    guard: Option<Expression<'a>>,
    body: B,
}

struct Analyses<'a, B> {
    has_bindings: bool,
    has_wildcard: bool,
    cases: Vec<CaseAnalysis<'a, B>>,
}

struct GenId {
    next: usize,
    prefix: &'static str,
    used: HashSet<String>,
}

impl GenId {
    fn new(prefix: &'static str) -> Self {
        Self {
            next: 0,
            prefix,
            used: HashSet::new(),
        }
    }

    fn add_usage(&mut self, name: &str) {
        if name.starts_with(self.prefix) {
            self.used.insert(name.to_string());
        }
    }

    fn next_name<'a>(&mut self, ast: &AstBuilder<'a>) -> Ident<'a> {
        loop {
            let candidate = format!("{}{}", self.prefix, self.next);
            self.next += 1;
            if self.used.insert(candidate.clone()) {
                return Ident::from_str_in(&candidate, ast);
            }
        }
    }
}

struct UsageCollector<'a> {
    gen_id: &'a mut GenId,
}

impl UsageCollector<'_> {
    fn collect_match_pattern(&mut self, pattern: &mut FlowMatchPattern<'_>) {
        match pattern {
            FlowMatchPattern::Binding(b) => self.gen_id.add_usage(b.id.name.as_str()),
            FlowMatchPattern::Identifier(id) => self.gen_id.add_usage(id.name.as_str()),
            FlowMatchPattern::As(a) => {
                self.gen_id.add_usage(a.id.name.as_str());
                self.collect_match_pattern(&mut a.pattern);
            }
            FlowMatchPattern::Or(o) => {
                for p in o.patterns.iter_mut() {
                    self.collect_match_pattern(p);
                }
            }
            FlowMatchPattern::Object(o) => {
                for prop in o.properties.iter_mut() {
                    self.collect_match_pattern(&mut prop.pattern);
                }
                if let Some(rest) = &mut o.rest
                    && let Some(arg) = &mut rest.argument
                {
                    self.gen_id.add_usage(arg.id.name.as_str());
                }
            }
            FlowMatchPattern::Array(a) => {
                for elem in a.elements.iter_mut() {
                    self.collect_match_pattern(elem);
                }
                if let Some(rest) = &mut a.rest
                    && let Some(arg) = &mut rest.argument
                {
                    self.gen_id.add_usage(arg.id.name.as_str());
                }
            }
            FlowMatchPattern::Instance(i) => {
                self.visit_expression(&mut i.constructor);
                for prop in i.properties.properties.iter_mut() {
                    self.collect_match_pattern(&mut prop.pattern);
                }
                if let Some(rest) = &mut i.properties.rest
                    && let Some(arg) = &mut rest.argument
                {
                    self.gen_id.add_usage(arg.id.name.as_str());
                }
            }
            FlowMatchPattern::StaticMemberExpression(m) => self.visit_expression(&mut m.object),
            FlowMatchPattern::ComputedMemberExpression(m) => {
                self.visit_expression(&mut m.object);
                self.visit_expression(&mut m.expression);
            }
            FlowMatchPattern::Wildcard(_)
            | FlowMatchPattern::NumericLiteral(_)
            | FlowMatchPattern::BigIntLiteral(_)
            | FlowMatchPattern::StringLiteral(_)
            | FlowMatchPattern::BooleanLiteral(_)
            | FlowMatchPattern::NullLiteral(_)
            | FlowMatchPattern::UnaryExpression(_) => {}
        }
    }
}

impl<'a> MutVisitor<'a> for UsageCollector<'_> {
    fn visit_expression(&mut self, expr: &mut Expression<'a>) {
        match expr {
            Expression::Identifier(id) => self.gen_id.add_usage(id.name.as_str()),
            Expression::UpdateExpression(u) => {
                if let SimpleAssignmentTarget::AssignmentTargetIdentifier(id) = &u.argument {
                    self.gen_id.add_usage(id.name.as_str());
                }
            }
            Expression::FlowMatchExpression(m) => {
                for case in m.cases.iter_mut() {
                    self.collect_match_pattern(&mut case.pattern);
                }
            }
            _ => {}
        }
        walk_expression(self, expr);
    }

    fn visit_binding_pattern(&mut self, pat: &mut BindingPattern<'a>) {
        if let BindingPattern::BindingIdentifier(id) = pat {
            self.gen_id.add_usage(id.name.as_str());
        }
        super::visit::walk_binding_pattern(self, pat);
    }

    fn visit_assignment_target(&mut self, target: &mut AssignmentTarget<'a>) {
        match target {
            AssignmentTarget::AssignmentTargetIdentifier(id) => {
                self.gen_id.add_usage(id.name.as_str());
            }
            AssignmentTarget::ObjectAssignmentTarget(obj) => {
                for prop in obj.properties.iter() {
                    if let AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) = prop {
                        self.gen_id.add_usage(p.binding.name.as_str());
                    }
                }
            }
            _ => {}
        }
        super::visit::walk_assignment_target(self, target);
    }

    fn visit_function(&mut self, func: &mut Function<'a>) {
        if let Some(id) = &func.id {
            self.gen_id.add_usage(id.name.as_str());
        }
        super::visit::walk_function(self, func);
    }

    fn visit_class(&mut self, class: &mut Class<'a>) {
        if let Some(id) = &class.id {
            self.gen_id.add_usage(id.name.as_str());
        }
        super::visit::walk_class(self, class);
    }

    fn visit_jsx_element_name(&mut self, name: &mut JSXElementName<'a>) {
        match name {
            JSXElementName::Identifier(id) => self.gen_id.add_usage(id.name.as_str()),
            JSXElementName::IdentifierReference(id) => self.gen_id.add_usage(id.name.as_str()),
            JSXElementName::MemberExpression(mem) => {
                let mut obj = &mem.object;
                loop {
                    match obj {
                        JSXMemberExpressionObject::IdentifierReference(id) => {
                            self.gen_id.add_usage(id.name.as_str());
                            break;
                        }
                        JSXMemberExpressionObject::MemberExpression(inner) => obj = &inner.object,
                        JSXMemberExpressionObject::ThisExpression(_) => break,
                    }
                }
            }
            JSXElementName::NamespacedName(_) | JSXElementName::ThisExpression(_) => {}
        }
    }

    fn visit_statement(&mut self, stmt: &mut Statement<'a>) {
        match stmt {
            Statement::LabeledStatement(labeled) => {
                self.gen_id.add_usage(labeled.label.name.as_str());
            }
            Statement::ImportDeclaration(imp) => {
                if let Some(specs) = &imp.specifiers {
                    for spec in specs.iter() {
                        match spec {
                            ImportDeclarationSpecifier::ImportSpecifier(s) => {
                                self.gen_id.add_usage(s.local.name.as_str());
                            }
                            ImportDeclarationSpecifier::ImportDefaultSpecifier(s) => {
                                self.gen_id.add_usage(s.local.name.as_str());
                            }
                            ImportDeclarationSpecifier::ImportNamespaceSpecifier(s) => {
                                self.gen_id.add_usage(s.local.name.as_str());
                            }
                        }
                    }
                }
            }
            Statement::FlowMatchStatement(m) => {
                for case in m.cases.iter_mut() {
                    self.collect_match_pattern(&mut case.pattern);
                }
            }
            _ => {}
        }
        walk_statement(self, stmt);
    }
}

struct MatchLowerer<'a> {
    ast: AstBuilder<'a>,
    gen_id: GenId,
    error: Option<BabelLoweringError>,
}

impl<'a> MatchLowerer<'a> {
    fn fail<T>(&mut self, span: Span, msg: impl Into<String>) -> Option<T> {
        if self.error.is_none() {
            self.error = Some(BabelLoweringError::syntax(span, msg));
        }
        None
    }

    fn check_binding(
        &mut self,
        span: Span,
        seen: &mut HashSet<String>,
        kind: VariableDeclarationKind,
        id: &BindingIdentifier<'a>,
    ) -> bool {
        let name = id.name.as_str();
        if !seen.insert(name.to_string()) {
            self.fail::<()>(
                span,
                format!("Duplicate variable name '{name}' in match case pattern."),
            );
            return false;
        }
        if kind == VariableDeclarationKind::Var {
            self.fail::<()>(
                span,
                "'var' bindings are not allowed. Use 'const' or 'let'.",
            );
            return false;
        }
        true
    }

    fn key_from_property_key(&self, key: &PropertyKey<'a>) -> MatchKey<'a> {
        match key {
            PropertyKey::StaticIdentifier(id) => MatchKey::Identifier(id.span, id.name),
            PropertyKey::StaticStringLiteral(lit) => MatchKey::String(lit.span, lit.value, lit.raw),
            PropertyKey::StaticNumericLiteral(lit) => {
                MatchKey::Number(lit.span, lit.value, lit.raw)
            }
            PropertyKey::StaticBigIntLiteral(lit) => MatchKey::BigInt(lit.span, lit.value, lit.raw),
            PropertyKey::StringLiteral(lit) => MatchKey::String(lit.span, lit.value, lit.raw),
            PropertyKey::NumericLiteral(lit) => MatchKey::Number(lit.span, lit.value, lit.raw),
            PropertyKey::BigIntLiteral(lit) => MatchKey::BigInt(lit.span, lit.value, lit.raw),
            PropertyKey::Identifier(id) => MatchKey::Identifier(id.span, id.name),
            other => MatchKey::Identifier(other.span(), Ident::from("")),
        }
    }

    fn needs_prop_exists(pattern: &FlowMatchPattern<'a>) -> bool {
        match pattern {
            FlowMatchPattern::Wildcard(_)
            | FlowMatchPattern::Binding(_)
            | FlowMatchPattern::Identifier(_)
            | FlowMatchPattern::StaticMemberExpression(_)
            | FlowMatchPattern::ComputedMemberExpression(_) => true,
            FlowMatchPattern::As(as_pat) => Self::needs_prop_exists(&as_pat.pattern),
            FlowMatchPattern::Or(or_pat) => or_pat.patterns.iter().any(Self::needs_prop_exists),
            _ => false,
        }
    }

    fn analyze_object_properties(
        &mut self,
        root_key: &[MatchKey<'a>],
        obj: &FlowMatchObjectPattern<'a>,
        seen: &mut HashSet<String>,
    ) -> Option<(Vec<Condition<'a>>, Vec<MatchBinding<'a>>)> {
        let mut conditions = Vec::new();
        let mut bindings = Vec::new();
        let mut excluded = Vec::new();
        let mut seen_names: HashSet<JSStr<'a>> = HashSet::new();

        for prop in obj.properties.iter() {
            let key = self.key_from_property_key(&prop.key);
            let name = key.to_js_str(&self.ast);
            if !seen_names.insert(name) {
                return self.fail(
                    prop.pattern.span(),
                    format!(
                        "Duplicate property name '{}' in match object pattern.",
                        key.display_name()
                    ),
                );
            }
            excluded.push(key.clone());
            if Self::needs_prop_exists(&prop.pattern) {
                conditions.push(Condition::PropExists {
                    key: root_key.to_vec(),
                    name,
                });
            }
            let mut child_key = root_key.to_vec();
            child_key.push(key);
            let (mut sub_conds, mut sub_binds) =
                self.analyze_pattern(&prop.pattern, &child_key, seen)?;
            conditions.append(&mut sub_conds);
            bindings.append(&mut sub_binds);
        }

        if let Some(rest) = &obj.rest
            && let Some(binding) = &rest.argument
        {
            if !self.check_binding(binding.span, seen, binding.kind, &binding.id) {
                return None;
            }
            bindings.push(MatchBinding::ObjectRest {
                key: root_key.to_vec(),
                kind: binding.kind,
                id: binding.id.clone_in(self.ast.allocator()),
                exclude: excluded,
            });
        }

        Some((conditions, bindings))
    }

    fn analyze_pattern(
        &mut self,
        pattern: &FlowMatchPattern<'a>,
        key: &[MatchKey<'a>],
        seen: &mut HashSet<String>,
    ) -> Option<(Vec<Condition<'a>>, Vec<MatchBinding<'a>>)> {
        match pattern {
            FlowMatchPattern::Wildcard(_) => Some((Vec::new(), Vec::new())),
            FlowMatchPattern::Binding(binding) => {
                if !self.check_binding(binding.span, seen, binding.kind, &binding.id) {
                    return None;
                }
                Some((
                    Vec::new(),
                    vec![MatchBinding::Id {
                        key: key.to_vec(),
                        kind: binding.kind,
                        id: binding.id.clone_in(self.ast.allocator()),
                    }],
                ))
            }
            FlowMatchPattern::As(as_pat) => {
                if matches!(as_pat.pattern, FlowMatchPattern::Binding(_)) {
                    return self.fail(
                        as_pat.span,
                        "Match 'as' patterns are not allowed directly on binding patterns.",
                    );
                }
                let (conditions, mut bindings) =
                    self.analyze_pattern(&as_pat.pattern, key, seen)?;
                let kind = as_pat.kind.unwrap_or(VariableDeclarationKind::Const);
                if !self.check_binding(as_pat.span, seen, kind, &as_pat.id) {
                    return None;
                }
                bindings.push(MatchBinding::Id {
                    key: key.to_vec(),
                    kind,
                    id: as_pat.id.clone_in(self.ast.allocator()),
                });
                Some((conditions, bindings))
            }
            FlowMatchPattern::Or(or_pat) => {
                let mut has_wildcard = false;
                let mut alternatives = Vec::new();
                for sub_pat in or_pat.patterns.iter() {
                    let (conds, binds) = self.analyze_pattern(sub_pat, key, seen)?;
                    if !binds.is_empty() {
                        return self.fail(
                            or_pat.span,
                            "Bindings in match 'or' patterns are not yet supported.",
                        );
                    }
                    has_wildcard |= conds.is_empty();
                    alternatives.push(conds);
                }
                if has_wildcard {
                    Some((Vec::new(), Vec::new()))
                } else {
                    Some((vec![Condition::Or(alternatives)], Vec::new()))
                }
            }
            FlowMatchPattern::UnaryExpression(unary) => {
                if let Expression::NumericLiteral(num) = &unary.argument
                    && num.value == 0.0
                {
                    return self.fail(
                        unary.span,
                        "'+0' and '-0' are not yet supported in match unary patterns.",
                    );
                }
                Some((
                    vec![Condition::Eq {
                        key: key.to_vec(),
                        arg: Expression::UnaryExpression(unary.clone_in(self.ast.allocator())),
                    }],
                    Vec::new(),
                ))
            }
            FlowMatchPattern::Identifier(id) => {
                if id.name.as_str() == "NaN" {
                    Some((vec![Condition::IsNan { key: key.to_vec() }], Vec::new()))
                } else {
                    Some((
                        vec![Condition::Eq {
                            key: key.to_vec(),
                            arg: Expression::Identifier(id.clone_in(self.ast.allocator())),
                        }],
                        Vec::new(),
                    ))
                }
            }
            FlowMatchPattern::NumericLiteral(lit) => Some((
                vec![Condition::Eq {
                    key: key.to_vec(),
                    arg: Expression::NumericLiteral(lit.clone_in(self.ast.allocator())),
                }],
                Vec::new(),
            )),
            FlowMatchPattern::BigIntLiteral(lit) => Some((
                vec![Condition::Eq {
                    key: key.to_vec(),
                    arg: Expression::BigIntLiteral(lit.clone_in(self.ast.allocator())),
                }],
                Vec::new(),
            )),
            FlowMatchPattern::StringLiteral(lit) => Some((
                vec![Condition::Eq {
                    key: key.to_vec(),
                    arg: Expression::StringLiteral(lit.clone_in(self.ast.allocator())),
                }],
                Vec::new(),
            )),
            FlowMatchPattern::BooleanLiteral(lit) => Some((
                vec![Condition::Eq {
                    key: key.to_vec(),
                    arg: Expression::BooleanLiteral(lit.clone_in(self.ast.allocator())),
                }],
                Vec::new(),
            )),
            FlowMatchPattern::NullLiteral(lit) => Some((
                vec![Condition::Eq {
                    key: key.to_vec(),
                    arg: Expression::NullLiteral(lit.clone_in(self.ast.allocator())),
                }],
                Vec::new(),
            )),
            FlowMatchPattern::StaticMemberExpression(mem) => Some((
                vec![Condition::Eq {
                    key: key.to_vec(),
                    arg: Expression::StaticMemberExpression(mem.clone_in(self.ast.allocator())),
                }],
                Vec::new(),
            )),
            FlowMatchPattern::ComputedMemberExpression(mem) => Some((
                vec![Condition::Eq {
                    key: key.to_vec(),
                    arg: Expression::ComputedMemberExpression(mem.clone_in(self.ast.allocator())),
                }],
                Vec::new(),
            )),
            FlowMatchPattern::Object(obj) => {
                let (mut conds, binds) = self.analyze_object_properties(key, obj, seen)?;
                conds.insert(0, Condition::Object { key: key.to_vec() });
                Some((conds, binds))
            }
            FlowMatchPattern::Instance(inst) => {
                let (mut conds, binds) =
                    self.analyze_object_properties(key, &inst.properties, seen)?;
                conds.insert(
                    0,
                    Condition::InstanceOf {
                        key: key.to_vec(),
                        constructor: inst.constructor.clone_in(self.ast.allocator()),
                    },
                );
                Some((conds, binds))
            }
            FlowMatchPattern::Array(arr) => {
                let mut conditions = vec![Condition::Array {
                    key: key.to_vec(),
                    length: arr.elements.len(),
                    at_least: arr.rest.is_some(),
                }];
                let mut bindings = Vec::new();
                for (index, elem) in arr.elements.iter().enumerate() {
                    let mut child_key = key.to_vec();
                    child_key.push(MatchKey::Number(elem.span(), index as f64, None));
                    let (mut sub_conds, mut sub_binds) =
                        self.analyze_pattern(elem, &child_key, seen)?;
                    conditions.append(&mut sub_conds);
                    bindings.append(&mut sub_binds);
                }
                if let Some(rest) = &arr.rest
                    && let Some(binding) = &rest.argument
                {
                    if !self.check_binding(binding.span, seen, binding.kind, &binding.id) {
                        return None;
                    }
                    bindings.push(MatchBinding::ArrayRest {
                        key: key.to_vec(),
                        kind: binding.kind,
                        id: binding.id.clone_in(self.ast.allocator()),
                        exclude: arr.elements.len(),
                    });
                }
                Some((conditions, bindings))
            }
        }
    }

    fn is_simple_argument(expr: &Expression<'a>) -> bool {
        match expr {
            Expression::Identifier(_) | Expression::Super(_) => true,
            Expression::StaticMemberExpression(m) => Self::is_simple_argument(&m.object),
            Expression::PrivateFieldExpression(m) => Self::is_simple_argument(&m.object),
            Expression::ComputedMemberExpression(m) => {
                matches!(
                    m.expression,
                    Expression::StringLiteral(_)
                        | Expression::NumericLiteral(_)
                        | Expression::BigIntLiteral(_)
                ) && Self::is_simple_argument(&m.object)
            }
            _ => false,
        }
    }

    fn expression_of_key(&self, root: &Expression<'a>, key: &[MatchKey<'a>]) -> Expression<'a> {
        let root_span = root.span();
        let mut acc = root.clone_in(self.ast.allocator());
        for k in key {
            match k {
                MatchKey::Identifier(span, name) => {
                    let prop = IdentifierName::new(*span, *name, &self.ast);
                    acc = Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                        root_span, acc, prop, false, &self.ast,
                    ));
                }
                other => {
                    let prop_expr = other.to_expression(&self.ast);
                    acc = Expression::ComputedMemberExpression(ComputedMemberExpression::boxed(
                        root_span, acc, prop_expr, false, &self.ast,
                    ));
                }
            }
        }
        acc
    }

    fn conjunction(&self, mut tests: Vec<Expression<'a>>) -> Expression<'a> {
        let first = tests.remove(0);
        tests.into_iter().fold(first, |left, right| {
            let sp = left.span();
            Expression::new_logical_expression(sp, left, LogicalOperator::And, right, &self.ast)
        })
    }

    fn disjunction(&self, mut tests: Vec<Expression<'a>>) -> Expression<'a> {
        let first = tests.remove(0);
        tests.into_iter().fold(first, |left, right| {
            let sp = left.span();
            Expression::new_logical_expression(sp, left, LogicalOperator::Or, right, &self.ast)
        })
    }

    fn typeof_equals(&self, value: Expression<'a>, type_name: &'static str) -> Expression<'a> {
        let sp = value.span();
        let unary = Expression::new_unary_expression(sp, UnaryOperator::Typeof, value, &self.ast);
        let lit = Expression::new_string_literal(sp, JSStr::from(type_name), None, &self.ast);
        Expression::new_binary_expression(sp, unary, BinaryOperator::StrictEquality, lit, &self.ast)
    }

    fn tests_of_condition(
        &self,
        root: &Expression<'a>,
        cond: &Condition<'a>,
    ) -> Vec<Expression<'a>> {
        let sp = root.span();
        match cond {
            Condition::Eq { key, arg } => vec![Expression::new_binary_expression(
                sp,
                self.expression_of_key(root, key),
                BinaryOperator::StrictEquality,
                arg.clone_in(self.ast.allocator()),
                &self.ast,
            )],
            Condition::IsNan { key } => {
                let number = Expression::new_identifier(sp, Ident::from("Number"), &self.ast);
                let is_nan = IdentifierName::new(sp, Ident::from("isNaN"), &self.ast);
                let callee = Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                    sp, number, is_nan, false, &self.ast,
                ));
                let args = ArenaVec::from_array_in(
                    [Argument::from(self.expression_of_key(root, key))],
                    &self.ast,
                );
                vec![Expression::new_call_expression(
                    sp, callee, None, args, false, &self.ast,
                )]
            }
            Condition::Array {
                key,
                length,
                at_least,
            } => {
                let value = self.expression_of_key(root, key);
                let array = Expression::new_identifier(sp, Ident::from("Array"), &self.ast);
                let is_array = IdentifierName::new(sp, Ident::from("isArray"), &self.ast);
                let callee = Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                    sp, array, is_array, false, &self.ast,
                ));
                let args = ArenaVec::from_array_in(
                    [Argument::from(value.clone_in(self.ast.allocator()))],
                    &self.ast,
                );
                let call =
                    Expression::new_call_expression(sp, callee, None, args, false, &self.ast);

                let len_ident = IdentifierName::new(sp, Ident::from("length"), &self.ast);
                let len_access = Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                    sp, value, len_ident, false, &self.ast,
                ));
                let len_lit = Expression::new_numeric_literal(sp, *length as f64, None, &self.ast);
                let op = if *at_least {
                    BinaryOperator::GreaterEqualThan
                } else {
                    BinaryOperator::StrictEquality
                };
                let len_cmp =
                    Expression::new_binary_expression(sp, len_access, op, len_lit, &self.ast);
                vec![call, len_cmp]
            }
            Condition::Object { key } => {
                let value = self.expression_of_key(root, key);
                let null_lit = Expression::new_null_literal(sp, &self.ast);
                let not_null = Expression::new_binary_expression(
                    sp,
                    value.clone_in(self.ast.allocator()),
                    BinaryOperator::StrictInequality,
                    null_lit,
                    &self.ast,
                );
                let obj = self.conjunction(vec![
                    self.typeof_equals(value.clone_in(self.ast.allocator()), "object"),
                    not_null,
                ]);
                vec![self.disjunction(vec![obj, self.typeof_equals(value, "function")])]
            }
            Condition::InstanceOf { key, constructor } => vec![Expression::new_binary_expression(
                sp,
                self.expression_of_key(root, key),
                BinaryOperator::Instanceof,
                constructor.clone_in(self.ast.allocator()),
                &self.ast,
            )],
            Condition::PropExists { key, name } => {
                let key_lit = Expression::new_string_literal(sp, *name, None, &self.ast);
                vec![Expression::new_binary_expression(
                    sp,
                    key_lit,
                    BinaryOperator::In,
                    self.expression_of_key(root, key),
                    &self.ast,
                )]
            }
            Condition::Or(alternatives) => {
                let alts = alternatives
                    .iter()
                    .map(|conds| self.conjunction(self.tests_of_conditions(root, conds)))
                    .collect();
                vec![self.disjunction(alts)]
            }
        }
    }

    fn tests_of_conditions(
        &self,
        root: &Expression<'a>,
        conditions: &[Condition<'a>],
    ) -> Vec<Expression<'a>> {
        conditions
            .iter()
            .flat_map(|cond| self.tests_of_condition(root, cond))
            .collect()
    }

    fn make_var_decl(
        &self,
        kind: VariableDeclarationKind,
        id: BindingPattern<'a>,
        init: Expression<'a>,
    ) -> Statement<'a> {
        let sp = init.span();
        let declarator = VariableDeclarator::new(sp, id, None, Some(init), false, &self.ast);
        let decls = ArenaVec::from_array_in([declarator], &self.ast);
        Statement::VariableDeclaration(VariableDeclaration::boxed(
            sp, kind, decls, false, &self.ast,
        ))
    }

    fn statements_of_bindings(
        &mut self,
        root: &Expression<'a>,
        bindings: &[MatchBinding<'a>],
    ) -> Vec<Statement<'a>> {
        let root_span = root.span();
        bindings
            .iter()
            .map(|binding| match binding {
                MatchBinding::Id { key, kind, id } => {
                    let pat = BindingPattern::BindingIdentifier(ArenaBox::new_in(
                        id.clone_in(self.ast.allocator()),
                        &self.ast,
                    ));
                    self.make_var_decl(*kind, pat, self.expression_of_key(root, key))
                }
                MatchBinding::ArrayRest {
                    key,
                    kind,
                    id,
                    exclude,
                } => {
                    let target = self.expression_of_key(root, key);
                    let slice_id = IdentifierName::new(root_span, Ident::from("slice"), &self.ast);
                    let callee = Expression::StaticMemberExpression(StaticMemberExpression::boxed(
                        root_span, target, slice_id, false, &self.ast,
                    ));
                    let num = Expression::new_numeric_literal(
                        root_span,
                        *exclude as f64,
                        None,
                        &self.ast,
                    );
                    let args = ArenaVec::from_array_in([Argument::from(num)], &self.ast);
                    let init = Expression::new_call_expression(
                        root_span, callee, None, args, false, &self.ast,
                    );
                    let pat = BindingPattern::BindingIdentifier(ArenaBox::new_in(
                        id.clone_in(self.ast.allocator()),
                        &self.ast,
                    ));
                    self.make_var_decl(*kind, pat, init)
                }
                MatchBinding::ObjectRest {
                    key,
                    kind,
                    id,
                    exclude,
                } => {
                    let mut props = ArenaVec::with_capacity_in(exclude.len(), &self.ast);
                    for ex in exclude {
                        let prop_key = match ex {
                            MatchKey::Identifier(span, name) => PropertyKey::StaticIdentifier(
                                IdentifierName::boxed(*span, *name, &self.ast),
                            ),
                            other => PropertyKey::from(other.to_expression(&self.ast)),
                        };
                        let temp_name = self.gen_id.next_name(&self.ast);
                        let temp_pat = BindingPattern::BindingIdentifier(BindingIdentifier::boxed(
                            root_span, temp_name, &self.ast,
                        ));
                        props.push(BindingProperty::new(
                            root_span, prop_key, temp_pat, false, &self.ast,
                        ));
                    }
                    let rest_arg = BindingPattern::BindingIdentifier(ArenaBox::new_in(
                        id.clone_in(self.ast.allocator()),
                        &self.ast,
                    ));
                    let rest = BindingRestElement::boxed(root_span, rest_arg, &self.ast);
                    let obj_pat = BindingPattern::ObjectPattern(ObjectPattern::boxed(
                        root_span,
                        props,
                        Some(rest),
                        &self.ast,
                    ));
                    self.make_var_decl(*kind, obj_pat, self.expression_of_key(root, key))
                }
            })
            .collect()
    }

    fn make_fallthrough(&self, root: &Expression<'a>) -> Statement<'a> {
        let sp = root.span();
        let prefix = Expression::new_string_literal(
            sp,
            JSStr::from(
                // @lint-ignore SPELL matches flow_parser's exact runtime error message
                "Match: No case succesfully matched. Make exhaustive or add a wildcard case using '_'. Argument: ",
            ),
            None,
            &self.ast,
        );
        let msg = Expression::new_binary_expression(
            sp,
            prefix,
            BinaryOperator::Addition,
            root.clone_in(self.ast.allocator()),
            &self.ast,
        );
        let err_ident = Expression::new_identifier(sp, Ident::from("Error"), &self.ast);
        let args = ArenaVec::from_array_in([Argument::from(msg)], &self.ast);
        let call = Expression::new_call_expression(sp, err_ident, None, args, false, &self.ast);
        Statement::new_throw_statement(sp, call, &self.ast)
    }

    fn make_block(&self, fallback: Span, stmts: Vec<Statement<'a>>) -> Statement<'a> {
        let sp = stmts.first().map_or(fallback, GetSpan::span);
        let body = ArenaVec::from_iter_in(stmts, &self.ast);
        Statement::new_block_statement(sp, body, &self.ast)
    }

    fn make_iife(
        &self,
        construct_span: Span,
        stmts: Vec<Statement<'a>>,
        param: Option<(Span, Ident<'a>)>,
        arg: Option<Expression<'a>>,
    ) -> Expression<'a> {
        let mut param_items = ArenaVec::new_in(&self.ast);
        if let Some((param_span, param_name)) = param {
            let pat = BindingPattern::BindingIdentifier(BindingIdentifier::boxed(
                param_span, param_name, &self.ast,
            ));
            param_items.push(FormalParameter::new_plain(param_span, pat, &self.ast));
        }
        let params = FormalParameters::boxed(
            construct_span,
            FormalParameterKind::ArrowFormalParameters,
            param_items,
            None,
            &self.ast,
        );
        let fn_body = FunctionBody::boxed(
            construct_span,
            ArenaVec::new_in(&self.ast),
            ArenaVec::from_iter_in(stmts, &self.ast),
            &self.ast,
        );
        let arrow = Expression::new_arrow_function_expression(
            construct_span,
            false,
            None,
            params,
            None,
            ArrowFunctionBody::FunctionBody(fn_body),
            &self.ast,
        );
        let mut call_args = ArenaVec::new_in(&self.ast);
        if let Some(a) = arg {
            call_args.push(Argument::from(a));
        }
        Expression::new_call_expression(construct_span, arrow, None, call_args, false, &self.ast)
    }

    fn lower_match_expression(
        &mut self,
        match_expr: &mut FlowMatchExpression<'a>,
    ) -> Option<Expression<'a>> {
        let construct_span = match_expr.span;
        let cases_vec = match_expr.cases.take_in(&self.ast);
        let mut has_bindings = false;
        let mut has_wildcard = false;
        let mut analyzed = Vec::new();
        for case in cases_vec {
            let (conditions, bindings) =
                self.analyze_pattern(&case.pattern, &[], &mut HashSet::new())?;
            has_bindings |= !bindings.is_empty();
            let catches_all = conditions.is_empty() && case.guard.is_none();
            analyzed.push(CaseAnalysis {
                conditions,
                bindings,
                guard: case.guard,
                body: case.body,
            });
            if catches_all {
                has_wildcard = true;
                break;
            }
        }
        let mut analyses = Analyses {
            has_bindings,
            has_wildcard,
            cases: analyzed,
        };

        let arg = match_expr.argument.take_in(&self.ast);
        let arg_span = arg.span();
        let simple = !analyses.has_bindings && Self::is_simple_argument(&arg);
        let generated_name = (!simple).then(|| self.gen_id.next_name(&self.ast));
        let root = match generated_name {
            Some(name) => Expression::new_identifier(arg_span, name, &self.ast),
            None => arg.clone_in(self.ast.allocator()),
        };

        if simple {
            let last = if analyses.has_wildcard {
                analyses.cases.pop().expect("wildcard case exists").body
            } else {
                let fallthrough = self.make_fallthrough(&root);
                self.make_iife(construct_span, vec![fallthrough], None, None)
            };
            let result = analyses
                .cases
                .into_iter()
                .rev()
                .fold(last, |alternate, case| {
                    let mut tests = self.tests_of_conditions(&root, &case.conditions);
                    if let Some(guard) = case.guard {
                        tests.push(guard);
                    }
                    let case_span = case.body.span();
                    let test = self.conjunction(tests);
                    Expression::new_conditional_expression(
                        case_span, test, case.body, alternate, &self.ast,
                    )
                });
            return Some(result);
        }

        let mut statements = Vec::new();
        for case in analyses.cases {
            let case_span = case.body.span();
            let ret_stmt = Statement::new_return_statement(case_span, Some(case.body), &self.ast);
            let body_stmt = if let Some(guard) = case.guard {
                Statement::new_if_statement(case_span, guard, ret_stmt, None, &self.ast)
            } else {
                ret_stmt
            };
            let mut case_body = self.statements_of_bindings(&root, &case.bindings);
            case_body.push(body_stmt);
            if case.conditions.is_empty() {
                if case.bindings.is_empty() {
                    statements.push(case_body.pop().expect("return statement exists"));
                } else {
                    statements.push(self.make_block(case_span, case_body));
                }
            } else {
                let test = self.conjunction(self.tests_of_conditions(&root, &case.conditions));
                let consequent = self.make_block(case_span, case_body);
                statements.push(Statement::new_if_statement(
                    case_span, test, consequent, None, &self.ast,
                ));
            }
        }
        if !analyses.has_wildcard {
            statements.push(self.make_fallthrough(&root));
        }

        let param = generated_name.map(|name| (arg_span, name));
        let call_arg = generated_name.map(|_| arg);
        Some(self.make_iife(construct_span, statements, param, call_arg))
    }

    fn lower_match_statement(
        &mut self,
        match_stmt: &mut FlowMatchStatement<'a>,
    ) -> Option<Statement<'a>> {
        let construct_span = match_stmt.span;
        let cases_vec = match_stmt.cases.take_in(&self.ast);
        let mut has_bindings = false;
        let mut has_wildcard = false;
        let mut analyzed = Vec::new();
        for case in cases_vec {
            let (conditions, bindings) =
                self.analyze_pattern(&case.pattern, &[], &mut HashSet::new())?;
            has_bindings |= !bindings.is_empty();
            let catches_all = conditions.is_empty() && case.guard.is_none();
            analyzed.push(CaseAnalysis {
                conditions,
                bindings,
                guard: case.guard,
                body: case.body,
            });
            if catches_all {
                has_wildcard = true;
                break;
            }
        }
        let analyses = Analyses {
            has_bindings,
            has_wildcard,
            cases: analyzed,
        };

        let label_name = self.gen_id.next_name(&self.ast);
        let arg = match_stmt.argument.take_in(&self.ast);
        let arg_span = arg.span();
        let simple = !analyses.has_bindings && Self::is_simple_argument(&arg);
        let generated_name = (!simple).then(|| self.gen_id.next_name(&self.ast));
        let root = match generated_name {
            Some(name) => Expression::new_identifier(arg_span, name, &self.ast),
            None => arg.clone_in(self.ast.allocator()),
        };

        let mut statements = Vec::new();
        if let Some(name) = generated_name {
            let pat = BindingPattern::BindingIdentifier(BindingIdentifier::boxed(
                arg_span, name, &self.ast,
            ));
            statements.push(self.make_var_decl(VariableDeclarationKind::Const, pat, arg));
        }

        for case in analyses.cases {
            let Statement::BlockStatement(mut block) = case.body else {
                return self.fail(
                    case.body.span(),
                    "Match statement case body must be a block.",
                );
            };
            let case_span = block.span;
            let mut body_stmts: Vec<Statement<'a>> =
                block.body.take_in(&self.ast).into_iter().collect();
            let break_label = LabelIdentifier::new(case_span, label_name, &self.ast);
            body_stmts.push(Statement::new_break_statement(
                case_span,
                Some(break_label),
                &self.ast,
            ));
            let guarded = if let Some(guard) = case.guard {
                let inner_block = self.make_block(case_span, body_stmts);
                vec![Statement::new_if_statement(
                    case_span,
                    guard,
                    inner_block,
                    None,
                    &self.ast,
                )]
            } else {
                body_stmts
            };
            let mut case_body = self.statements_of_bindings(&root, &case.bindings);
            case_body.extend(guarded);
            if case.conditions.is_empty() {
                statements.push(self.make_block(case_span, case_body));
            } else {
                let test = self.conjunction(self.tests_of_conditions(&root, &case.conditions));
                let consequent = self.make_block(case_span, case_body);
                statements.push(Statement::new_if_statement(
                    case_span, test, consequent, None, &self.ast,
                ));
            }
        }

        if !analyses.has_wildcard {
            statements.push(self.make_fallthrough(&root));
        }

        let body = self.make_block(construct_span, statements);
        let label = LabelIdentifier::new(construct_span, label_name, &self.ast);
        Some(Statement::new_labeled_statement(
            construct_span,
            label,
            body,
            &self.ast,
        ))
    }
}

impl<'a> MutVisitor<'a> for MatchLowerer<'a> {
    fn visit_expression(&mut self, expr: &mut Expression<'a>) {
        if self.error.is_some() {
            return;
        }
        if let Expression::FlowMatchExpression(match_expr) = expr {
            if let Some(mut lowered) = self.lower_match_expression(match_expr) {
                self.visit_expression(&mut lowered);
                *expr = lowered;
            }
            return;
        }
        walk_expression(self, expr);
    }

    fn visit_statement(&mut self, stmt: &mut Statement<'a>) {
        if self.error.is_some() {
            return;
        }
        if let Statement::FlowMatchStatement(match_stmt) = stmt {
            if let Some(mut lowered) = self.lower_match_statement(match_stmt) {
                self.visit_statement(&mut lowered);
                *stmt = lowered;
            }
            return;
        }
        walk_statement(self, stmt);
    }
}

pub fn lower_program<'a>(
    allocator: &'a Allocator,
    program: &mut Program<'a>,
) -> Result<(), BabelLoweringError> {
    let mut gen_id = GenId::new("$$gen$m");
    UsageCollector {
        gen_id: &mut gen_id,
    }
    .visit_program(program);

    let mut lowerer = MatchLowerer {
        ast: AstBuilder::from_program(allocator, program),
        gen_id,
        error: None,
    };
    lowerer.visit_program(program);

    if let Some(err) = lowerer.error {
        Err(err)
    } else {
        Ok(())
    }
}
