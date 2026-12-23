/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Minimal mutable AST traversal helpers shared across Babel lowering passes.

use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;

/// Mutable visitor trait for rewriting `flow_oxc_ast` nodes in place.
///
/// Default implementations descend into every nested statement list, statement,
/// expression, class, function, object, pattern, and JSX subtree.
pub trait MutVisitor<'a>: Sized {
    fn visit_program(&mut self, program: &mut Program<'a>) {
        self.visit_statements(&mut program.body);
    }

    fn visit_statements(&mut self, stmts: &mut ArenaVec<'a, Statement<'a>>) {
        for stmt in stmts.iter_mut() {
            self.visit_statement(stmt);
        }
    }

    fn visit_statement(&mut self, stmt: &mut Statement<'a>) {
        walk_statement(self, stmt);
    }

    fn visit_expression(&mut self, expr: &mut Expression<'a>) {
        walk_expression(self, expr);
    }

    fn visit_function(&mut self, func: &mut Function<'a>) {
        walk_function(self, func);
    }

    fn visit_class(&mut self, class: &mut Class<'a>) {
        walk_class(self, class);
    }

    fn visit_variable_declaration(&mut self, decl: &mut VariableDeclaration<'a>) {
        walk_variable_declaration(self, decl);
    }

    fn visit_binding_pattern(&mut self, pat: &mut BindingPattern<'a>) {
        walk_binding_pattern(self, pat);
    }

    fn visit_assignment_target(&mut self, target: &mut AssignmentTarget<'a>) {
        walk_assignment_target(self, target);
    }

    fn visit_jsx_element_name(&mut self, name: &mut JSXElementName<'a>) {
        let _ = name;
    }
}

pub fn walk_statement<'a, V: MutVisitor<'a>>(v: &mut V, stmt: &mut Statement<'a>) {
    match stmt {
        Statement::BlockStatement(block) => v.visit_statements(&mut block.body),
        Statement::DoWhileStatement(s) => {
            v.visit_statement(&mut s.body);
            v.visit_expression(&mut s.test);
        }
        Statement::ExpressionStatement(s) => v.visit_expression(&mut s.expression),
        Statement::ForInStatement(s) => {
            walk_for_statement_left(v, &mut s.left);
            v.visit_expression(&mut s.right);
            v.visit_statement(&mut s.body);
        }
        Statement::ForOfStatement(s) => {
            walk_for_statement_left(v, &mut s.left);
            v.visit_expression(&mut s.right);
            v.visit_statement(&mut s.body);
        }
        Statement::ForStatement(s) => {
            if let Some(init) = &mut s.init {
                match init {
                    ForStatementInit::VariableDeclaration(decl) => {
                        v.visit_variable_declaration(decl);
                    }
                    _ => {
                        if let Some(expr) = init.as_expression_mut() {
                            v.visit_expression(expr);
                        }
                    }
                }
            }
            if let Some(test) = &mut s.test {
                v.visit_expression(test);
            }
            if let Some(update) = &mut s.update {
                v.visit_expression(update);
            }
            v.visit_statement(&mut s.body);
        }
        Statement::IfStatement(s) => {
            v.visit_expression(&mut s.test);
            v.visit_statement(&mut s.consequent);
            if let Some(alt) = &mut s.alternate {
                v.visit_statement(alt);
            }
        }
        Statement::LabeledStatement(s) => v.visit_statement(&mut s.body),
        Statement::ReturnStatement(s) => {
            if let Some(arg) = &mut s.argument {
                v.visit_expression(arg);
            }
        }
        Statement::SwitchStatement(s) => {
            v.visit_expression(&mut s.discriminant);
            for case in s.cases.iter_mut() {
                if let Some(test) = &mut case.test {
                    v.visit_expression(test);
                }
                v.visit_statements(&mut case.consequent);
            }
        }
        Statement::ThrowStatement(s) => v.visit_expression(&mut s.argument),
        Statement::TryStatement(s) => {
            v.visit_statements(&mut s.block.body);
            if let Some(handler) = &mut s.handler {
                if let Some(param) = &mut handler.param {
                    v.visit_binding_pattern(&mut param.pattern);
                }
                v.visit_statements(&mut handler.body.body);
            }
            if let Some(finalizer) = &mut s.finalizer {
                v.visit_statements(&mut finalizer.body);
            }
        }
        Statement::WhileStatement(s) => {
            v.visit_expression(&mut s.test);
            v.visit_statement(&mut s.body);
        }
        Statement::WithStatement(s) => {
            v.visit_expression(&mut s.object);
            v.visit_statement(&mut s.body);
        }
        Statement::FlowMatchStatement(m) => {
            v.visit_expression(&mut m.argument);
            for case in m.cases.iter_mut() {
                if let Some(guard) = &mut case.guard {
                    v.visit_expression(guard);
                }
                v.visit_statement(&mut case.body);
            }
        }
        Statement::VariableDeclaration(decl) => v.visit_variable_declaration(decl),
        Statement::FunctionDeclaration(func) => v.visit_function(func),
        Statement::ClassDeclaration(class) => v.visit_class(class),
        Statement::FlowComponentDeclaration(comp) => {
            for param in comp.params.items.iter_mut() {
                v.visit_binding_pattern(&mut param.local);
                if let Some(init) = &mut param.initializer {
                    v.visit_expression(init);
                }
            }
            if let Some(rest) = &mut comp.params.rest {
                v.visit_binding_pattern(&mut rest.argument);
            }
            if let Some(body) = &mut comp.body {
                v.visit_statements(&mut body.statements);
            }
        }
        Statement::TSEnumDeclaration(en) => {
            for member in en.body.members.iter_mut() {
                if let Some(init) = &mut member.initializer {
                    v.visit_expression(init);
                }
            }
        }
        Statement::TSExternalModuleDeclaration(m) => {
            if let Some(body) = &mut m.body {
                v.visit_statements(&mut body.body);
            }
        }
        Statement::TSNamespaceDeclaration(m) => {
            walk_ts_namespace_body(v, &mut m.body);
        }
        Statement::TSGlobalDeclaration(m) => {
            v.visit_statements(&mut m.body.body);
        }
        Statement::ExportDeclaration(exp) => walk_declaration(v, &mut exp.declaration),
        Statement::ExportDefaultDeclaration(exp) => match &mut exp.declaration {
            ExportDefaultDeclarationKind::FunctionDeclaration(func) => v.visit_function(func),
            ExportDefaultDeclarationKind::ClassDeclaration(class) => v.visit_class(class),
            ExportDefaultDeclarationKind::FlowComponentDeclaration(comp) => {
                for param in comp.params.items.iter_mut() {
                    v.visit_binding_pattern(&mut param.local);
                    if let Some(init) = &mut param.initializer {
                        v.visit_expression(init);
                    }
                }
                if let Some(rest) = &mut comp.params.rest {
                    v.visit_binding_pattern(&mut rest.argument);
                }
                if let Some(body) = &mut comp.body {
                    v.visit_statements(&mut body.statements);
                }
            }
            ExportDefaultDeclarationKind::TSEnumDeclaration(en) => {
                for member in en.body.members.iter_mut() {
                    if let Some(init) = &mut member.initializer {
                        v.visit_expression(init);
                    }
                }
            }
            _ => {
                if let Some(expr) = exp.declaration.as_expression_mut() {
                    v.visit_expression(expr);
                }
            }
        },
        Statement::TSExportAssignment(exp) => v.visit_expression(&mut exp.expression),
        Statement::BreakStatement(_)
        | Statement::ContinueStatement(_)
        | Statement::DebuggerStatement(_)
        | Statement::EmptyStatement(_)
        | Statement::FlowDeclareModuleExports(_)
        | Statement::TSTypeAliasDeclaration(_)
        | Statement::TSInterfaceDeclaration(_)
        | Statement::TSImportEqualsDeclaration(_)
        | Statement::FlowOpaqueTypeDeclaration(_)
        | Statement::FlowDeclareClass(_)
        | Statement::FlowDeclareFunction(_)
        | Statement::ImportDeclaration(_)
        | Statement::ExportAllDeclaration(_)
        | Statement::ExportNamedDeclaration(_)
        | Statement::ExportFromDeclaration(_)
        | Statement::TSNamespaceExportDeclaration(_) => {}
    }
}

fn walk_ts_namespace_body<'a, V: MutVisitor<'a>>(
    v: &mut V,
    body: &mut TSNamespaceDeclarationBody<'a>,
) {
    match body {
        TSNamespaceDeclarationBody::TSModuleBlock(block) => v.visit_statements(&mut block.body),
        TSNamespaceDeclarationBody::TSNamespaceDeclaration(inner) => {
            walk_ts_namespace_body(v, &mut inner.body);
        }
    }
}

fn walk_declaration<'a, V: MutVisitor<'a>>(v: &mut V, decl: &mut Declaration<'a>) {
    match decl {
        Declaration::VariableDeclaration(d) => v.visit_variable_declaration(d),
        Declaration::FunctionDeclaration(f) => v.visit_function(f),
        Declaration::ClassDeclaration(c) => v.visit_class(c),
        Declaration::FlowComponentDeclaration(comp) => {
            for param in comp.params.items.iter_mut() {
                v.visit_binding_pattern(&mut param.local);
                if let Some(init) = &mut param.initializer {
                    v.visit_expression(init);
                }
            }
            if let Some(rest) = &mut comp.params.rest {
                v.visit_binding_pattern(&mut rest.argument);
            }
            if let Some(body) = &mut comp.body {
                v.visit_statements(&mut body.statements);
            }
        }
        Declaration::TSEnumDeclaration(en) => {
            for member in en.body.members.iter_mut() {
                if let Some(init) = &mut member.initializer {
                    v.visit_expression(init);
                }
            }
        }
        Declaration::TSExternalModuleDeclaration(m) => {
            if let Some(body) = &mut m.body {
                v.visit_statements(&mut body.body);
            }
        }
        Declaration::TSNamespaceDeclaration(m) => walk_ts_namespace_body(v, &mut m.body),
        Declaration::TSGlobalDeclaration(m) => v.visit_statements(&mut m.body.body),
        Declaration::TSTypeAliasDeclaration(_)
        | Declaration::TSInterfaceDeclaration(_)
        | Declaration::TSImportEqualsDeclaration(_)
        | Declaration::FlowOpaqueTypeDeclaration(_)
        | Declaration::FlowDeclareClass(_)
        | Declaration::FlowDeclareFunction(_) => {}
    }
}

fn walk_for_statement_left<'a, V: MutVisitor<'a>>(v: &mut V, left: &mut ForStatementLeft<'a>) {
    match left {
        ForStatementLeft::VariableDeclaration(decl) => v.visit_variable_declaration(decl),
        _ => {
            if let Some(target) = left.as_assignment_target_mut() {
                v.visit_assignment_target(target);
            }
        }
    }
}

pub fn walk_variable_declaration<'a, V: MutVisitor<'a>>(
    v: &mut V,
    decl: &mut VariableDeclaration<'a>,
) {
    for declarator in decl.declarations.iter_mut() {
        v.visit_binding_pattern(&mut declarator.id);
        if let Some(init) = &mut declarator.init {
            v.visit_expression(init);
        }
    }
}

pub fn walk_function<'a, V: MutVisitor<'a>>(v: &mut V, func: &mut Function<'a>) {
    walk_formal_parameters(v, &mut func.params);
    if let Some(body) = &mut func.body {
        v.visit_statements(&mut body.statements);
    }
}

pub fn walk_formal_parameters<'a, V: MutVisitor<'a>>(v: &mut V, params: &mut FormalParameters<'a>) {
    for param in params.items.iter_mut() {
        for dec in param.decorators.iter_mut() {
            v.visit_expression(&mut dec.expression);
        }
        v.visit_binding_pattern(&mut param.pattern);
        if let Some(init) = &mut param.initializer {
            v.visit_expression(init);
        }
    }
    if let Some(rest) = &mut params.rest {
        v.visit_binding_pattern(&mut rest.rest.argument);
    }
}

pub fn walk_class<'a, V: MutVisitor<'a>>(v: &mut V, class: &mut Class<'a>) {
    for dec in class.decorators.iter_mut() {
        v.visit_expression(&mut dec.expression);
    }
    if let Some(heritage) = &mut class.heritage {
        v.visit_expression(&mut heritage.expression);
    }
    for elem in class.body.body.iter_mut() {
        match elem {
            ClassElement::StaticBlock(block) => v.visit_statements(&mut block.body),
            ClassElement::MethodDefinition(m) => {
                for dec in m.decorators.iter_mut() {
                    v.visit_expression(&mut dec.expression);
                }
                walk_property_key(v, &mut m.key);
                v.visit_function(&mut m.value);
            }
            ClassElement::PropertyDefinition(p) => {
                for dec in p.decorators.iter_mut() {
                    v.visit_expression(&mut dec.expression);
                }
                walk_property_key(v, &mut p.key);
                if let Some(val) = &mut p.value {
                    v.visit_expression(val);
                }
            }
            ClassElement::AccessorProperty(p) => {
                for dec in p.decorators.iter_mut() {
                    v.visit_expression(&mut dec.expression);
                }
                walk_property_key(v, &mut p.key);
                if let Some(val) = &mut p.value {
                    v.visit_expression(val);
                }
            }
            ClassElement::TSIndexSignature(_)
            | ClassElement::FlowObjectTypeIndexer(_)
            | ClassElement::FlowObjectTypeCallProperty(_) => {}
        }
    }
}

pub fn walk_property_key<'a, V: MutVisitor<'a>>(v: &mut V, key: &mut PropertyKey<'a>) {
    if let Some(expr) = key.as_expression_mut() {
        v.visit_expression(expr);
    }
}

pub fn walk_binding_pattern<'a, V: MutVisitor<'a>>(v: &mut V, pat: &mut BindingPattern<'a>) {
    match pat {
        BindingPattern::BindingIdentifier(_) => {}
        BindingPattern::ObjectPattern(obj) => {
            for prop in obj.properties.iter_mut() {
                walk_property_key(v, &mut prop.key);
                v.visit_binding_pattern(&mut prop.value);
            }
            if let Some(rest) = &mut obj.rest {
                v.visit_binding_pattern(&mut rest.argument);
            }
        }
        BindingPattern::ArrayPattern(arr) => {
            for elem in arr.elements.iter_mut() {
                if let Some(pat) = elem.as_binding_pattern_mut() {
                    v.visit_binding_pattern(pat);
                }
            }
            if let Some(rest) = &mut arr.rest {
                v.visit_binding_pattern(&mut rest.argument);
            }
        }
        BindingPattern::AssignmentPattern(assign) => {
            v.visit_binding_pattern(&mut assign.left);
            v.visit_expression(&mut assign.right);
        }
    }
}

pub fn walk_assignment_target<'a, V: MutVisitor<'a>>(v: &mut V, target: &mut AssignmentTarget<'a>) {
    match target {
        AssignmentTarget::AssignmentTargetIdentifier(_) => {}
        AssignmentTarget::ComputedMemberExpression(m) => {
            v.visit_expression(&mut m.object);
            v.visit_expression(&mut m.expression);
        }
        AssignmentTarget::StaticMemberExpression(m) => v.visit_expression(&mut m.object),
        AssignmentTarget::PrivateFieldExpression(m) => v.visit_expression(&mut m.object),
        AssignmentTarget::TSAsExpression(e) => v.visit_expression(&mut e.expression),
        AssignmentTarget::TSSatisfiesExpression(e) => v.visit_expression(&mut e.expression),
        AssignmentTarget::TSNonNullExpression(e) => v.visit_expression(&mut e.expression),
        AssignmentTarget::TSTypeAssertion(e) => v.visit_expression(&mut e.expression),
        AssignmentTarget::ArrayAssignmentTarget(arr) => {
            for elem in arr.elements.iter_mut() {
                if let Some(target) = elem.as_assignment_target_maybe_default_mut() {
                    walk_assignment_target_maybe_default(v, target);
                }
            }
            if let Some(rest) = &mut arr.rest {
                v.visit_assignment_target(&mut rest.target);
            }
        }
        AssignmentTarget::ObjectAssignmentTarget(obj) => {
            for prop in obj.properties.iter_mut() {
                match prop {
                    AssignmentTargetProperty::AssignmentTargetPropertyIdentifier(p) => {
                        if let Some(init) = &mut p.init {
                            v.visit_expression(init);
                        }
                    }
                    AssignmentTargetProperty::AssignmentTargetPropertyProperty(p) => {
                        walk_property_key(v, &mut p.name);
                        walk_assignment_target_maybe_default(v, &mut p.binding);
                    }
                }
            }
            if let Some(rest) = &mut obj.rest {
                v.visit_assignment_target(&mut rest.target);
            }
        }
    }
}

fn walk_assignment_target_maybe_default<'a, V: MutVisitor<'a>>(
    v: &mut V,
    target: &mut AssignmentTargetMaybeDefault<'a>,
) {
    match target {
        AssignmentTargetMaybeDefault::AssignmentTargetWithDefault(d) => {
            v.visit_assignment_target(&mut d.binding);
            v.visit_expression(&mut d.init);
        }
        _ => {
            if let Some(t) = target.as_assignment_target_mut() {
                v.visit_assignment_target(t);
            }
        }
    }
}

pub fn walk_expression<'a, V: MutVisitor<'a>>(v: &mut V, expr: &mut Expression<'a>) {
    match expr {
        Expression::ArrayExpression(arr) => {
            for elem in arr.elements.iter_mut() {
                match elem {
                    ArrayExpressionElement::SpreadElement(s) => v.visit_expression(&mut s.argument),
                    ArrayExpressionElement::Elision(_) => {}
                    _ => {
                        if let Some(e) = elem.as_expression_mut() {
                            v.visit_expression(e);
                        }
                    }
                }
            }
        }
        Expression::ArrowFunctionExpression(arrow) => {
            walk_formal_parameters(v, &mut arrow.params);
            match &mut arrow.body {
                ArrowFunctionBody::FunctionBody(body) => v.visit_statements(&mut body.statements),
                _ => {
                    if let Some(e) = arrow.body.as_expression_mut() {
                        v.visit_expression(e);
                    }
                }
            }
        }
        Expression::AssignmentExpression(a) => {
            v.visit_assignment_target(&mut a.left);
            v.visit_expression(&mut a.right);
        }
        Expression::AwaitExpression(e) => v.visit_expression(&mut e.argument),
        Expression::BinaryExpression(b) => {
            v.visit_expression(&mut b.left);
            v.visit_expression(&mut b.right);
        }
        Expression::CallExpression(c) => {
            v.visit_expression(&mut c.callee);
            walk_arguments(v, &mut c.arguments);
        }
        Expression::ChainExpression(c) => walk_chain_element(v, &mut c.expression),
        Expression::ClassExpression(c) => v.visit_class(c),
        Expression::ConditionalExpression(c) => {
            v.visit_expression(&mut c.test);
            v.visit_expression(&mut c.consequent);
            v.visit_expression(&mut c.alternate);
        }
        Expression::FunctionExpression(f) => v.visit_function(f),
        Expression::ImportExpression(i) => {
            v.visit_expression(&mut i.source);
            if let Some(opts) = &mut i.options {
                v.visit_expression(opts);
            }
        }
        Expression::LogicalExpression(l) => {
            v.visit_expression(&mut l.left);
            v.visit_expression(&mut l.right);
        }
        Expression::NewExpression(n) => {
            v.visit_expression(&mut n.callee);
            walk_arguments(v, &mut n.arguments);
        }
        Expression::ObjectExpression(o) => {
            for prop in o.properties.iter_mut() {
                match prop {
                    ObjectPropertyKind::ObjectProperty(p) => {
                        walk_property_key(v, &mut p.key);
                        v.visit_expression(&mut p.value);
                    }
                    ObjectPropertyKind::MethodProperty(m) => {
                        walk_property_key(v, &mut m.key);
                        v.visit_function(&mut m.value);
                    }
                    ObjectPropertyKind::SpreadProperty(s) => v.visit_expression(&mut s.argument),
                }
            }
        }
        Expression::ParenthesizedExpression(p) => v.visit_expression(&mut p.expression),
        Expression::SequenceExpression(s) => {
            for e in s.expressions.iter_mut() {
                v.visit_expression(e);
            }
        }
        Expression::TaggedTemplateExpression(t) => {
            v.visit_expression(&mut t.tag);
            for e in t.quasi.expressions.iter_mut() {
                v.visit_expression(e);
            }
        }
        Expression::TemplateLiteral(t) => {
            for e in t.expressions.iter_mut() {
                v.visit_expression(e);
            }
        }
        Expression::UnaryExpression(u) => v.visit_expression(&mut u.argument),
        Expression::UpdateExpression(u) => match &mut u.argument {
            SimpleAssignmentTarget::AssignmentTargetIdentifier(_) => {}
            SimpleAssignmentTarget::ComputedMemberExpression(m) => {
                v.visit_expression(&mut m.object);
                v.visit_expression(&mut m.expression);
            }
            SimpleAssignmentTarget::StaticMemberExpression(m) => v.visit_expression(&mut m.object),
            SimpleAssignmentTarget::PrivateFieldExpression(m) => v.visit_expression(&mut m.object),
            SimpleAssignmentTarget::TSAsExpression(e) => v.visit_expression(&mut e.expression),
            SimpleAssignmentTarget::TSSatisfiesExpression(e) => {
                v.visit_expression(&mut e.expression);
            }
            SimpleAssignmentTarget::TSNonNullExpression(e) => {
                v.visit_expression(&mut e.expression);
            }
            SimpleAssignmentTarget::TSTypeAssertion(e) => v.visit_expression(&mut e.expression),
        },
        Expression::YieldExpression(y) => {
            if let Some(arg) = &mut y.argument {
                v.visit_expression(arg);
            }
        }
        Expression::ComputedMemberExpression(m) => {
            v.visit_expression(&mut m.object);
            v.visit_expression(&mut m.expression);
        }
        Expression::StaticMemberExpression(m) => v.visit_expression(&mut m.object),
        Expression::PrivateFieldExpression(m) => v.visit_expression(&mut m.object),
        Expression::JSXElement(el) => walk_jsx_element(v, el),
        Expression::JSXFragment(fr) => {
            for child in fr.children.iter_mut() {
                walk_jsx_child(v, child);
            }
        }
        Expression::TSAsExpression(e) => v.visit_expression(&mut e.expression),
        Expression::TSSatisfiesExpression(e) => v.visit_expression(&mut e.expression),
        Expression::TSTypeAssertion(e) => v.visit_expression(&mut e.expression),
        Expression::TSNonNullExpression(e) => v.visit_expression(&mut e.expression),
        Expression::TSInstantiationExpression(e) => v.visit_expression(&mut e.expression),
        Expression::FlowTypeCastExpression(e) => v.visit_expression(&mut e.expression),
        Expression::FlowRecordExpression(r) => {
            v.visit_expression(&mut r.constructor);
            for prop in r.properties.properties.iter_mut() {
                match prop {
                    ObjectPropertyKind::ObjectProperty(p) => {
                        walk_property_key(v, &mut p.key);
                        v.visit_expression(&mut p.value);
                    }
                    ObjectPropertyKind::MethodProperty(m) => {
                        walk_property_key(v, &mut m.key);
                        v.visit_function(&mut m.value);
                    }
                    ObjectPropertyKind::SpreadProperty(s) => v.visit_expression(&mut s.argument),
                }
            }
        }
        Expression::FlowMatchExpression(m) => {
            v.visit_expression(&mut m.argument);
            for case in m.cases.iter_mut() {
                if let Some(guard) = &mut case.guard {
                    v.visit_expression(guard);
                }
                v.visit_expression(&mut case.body);
            }
        }
        Expression::PrivateInExpression(e) => v.visit_expression(&mut e.right),
        Expression::BooleanLiteral(_)
        | Expression::NullLiteral(_)
        | Expression::NumericLiteral(_)
        | Expression::BigIntLiteral(_)
        | Expression::RegExpLiteral(_)
        | Expression::StringLiteral(_)
        | Expression::Identifier(_)
        | Expression::NewTarget(_)
        | Expression::ImportMeta(_)
        | Expression::Super(_)
        | Expression::ThisExpression(_)
        | Expression::V8IntrinsicExpression(_) => {}
    }
}

fn walk_arguments<'a, V: MutVisitor<'a>>(v: &mut V, args: &mut ArenaVec<'a, Argument<'a>>) {
    for arg in args.iter_mut() {
        match arg {
            Argument::SpreadElement(s) => v.visit_expression(&mut s.argument),
            _ => {
                if let Some(e) = arg.as_expression_mut() {
                    v.visit_expression(e);
                }
            }
        }
    }
}

fn walk_chain_element<'a, V: MutVisitor<'a>>(v: &mut V, elem: &mut ChainElement<'a>) {
    match elem {
        ChainElement::CallExpression(c) => {
            v.visit_expression(&mut c.callee);
            walk_arguments(v, &mut c.arguments);
        }
        ChainElement::TSNonNullExpression(e) => v.visit_expression(&mut e.expression),
        ChainElement::ComputedMemberExpression(m) => {
            v.visit_expression(&mut m.object);
            v.visit_expression(&mut m.expression);
        }
        ChainElement::StaticMemberExpression(m) => v.visit_expression(&mut m.object),
        ChainElement::PrivateFieldExpression(m) => v.visit_expression(&mut m.object),
    }
}

fn walk_jsx_element<'a, V: MutVisitor<'a>>(v: &mut V, el: &mut JSXElement<'a>) {
    v.visit_jsx_element_name(&mut el.opening_element.name);
    for attr in el.opening_element.attributes.iter_mut() {
        match attr {
            JSXAttributeItem::Attribute(a) => {
                if let Some(val) = &mut a.value {
                    match val {
                        JSXAttributeValue::ExpressionContainer(c) => {
                            if let Some(e) = c.expression.as_expression_mut() {
                                v.visit_expression(e);
                            }
                        }
                        JSXAttributeValue::Element(e) => walk_jsx_element(v, e),
                        JSXAttributeValue::Fragment(f) => {
                            for child in f.children.iter_mut() {
                                walk_jsx_child(v, child);
                            }
                        }
                        JSXAttributeValue::StringLiteral(_) => {}
                    }
                }
            }
            JSXAttributeItem::SpreadAttribute(s) => v.visit_expression(&mut s.argument),
        }
    }
    for child in el.children.iter_mut() {
        walk_jsx_child(v, child);
    }
}

fn walk_jsx_child<'a, V: MutVisitor<'a>>(v: &mut V, child: &mut JSXChild<'a>) {
    match child {
        JSXChild::Element(e) => walk_jsx_element(v, e),
        JSXChild::Fragment(f) => {
            for c in f.children.iter_mut() {
                walk_jsx_child(v, c);
            }
        }
        JSXChild::ExpressionContainer(c) => {
            if let Some(e) = c.expression.as_expression_mut() {
                v.visit_expression(e);
            }
        }
        JSXChild::Spread(s) => v.visit_expression(&mut s.expression),
        JSXChild::Text(_) => {}
    }
}
