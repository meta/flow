/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Code generation for Flow nodes.

use flow_oxc_ast::ast::*;
use flow_oxc_syntax::precedence::Precedence;

use crate::Codegen;
use crate::Context;
use crate::r#gen::Gen;
use crate::r#gen::GenExpr;
use crate::r#gen::parenthesize_check_type_of_postfix_type;

impl Codegen<'_> {
    /// Print a Flow declaration statement, including its terminator.
    pub(crate) fn print_flow_declaration(&mut self, decl: &Declaration<'_>, ctx: Context) {
        if decl.declare() {
            self.print_space_before_identifier();
            self.print_str("declare ");
        }
        self.print_flow_declaration_body(decl, ctx);
    }

    /// Print a Flow declaration body (without leading `declare `) and its terminator.
    pub(crate) fn print_flow_declaration_body(&mut self, decl: &Declaration<'_>, ctx: Context) {
        let needs_semicolon = match decl {
            Declaration::FlowOpaqueTypeDeclaration(decl) => {
                decl.print(self, ctx);
                true
            }
            Declaration::FlowDeclareClass(decl) => {
                decl.print(self, ctx);
                false
            }
            Declaration::FlowDeclareFunction(decl) => {
                decl.print(self, ctx);
                true
            }
            Declaration::FlowComponentDeclaration(decl) => {
                decl.print(self, ctx);
                decl.body.is_none()
            }
            _ => unreachable!("not a Flow declaration"),
        };
        self.print_flow_declaration_end(needs_semicolon);
    }

    pub(crate) fn print_flow_declaration_end(&mut self, needs_semicolon: bool) {
        if needs_semicolon {
            self.print_semicolon_after_statement();
        } else {
            self.needs_semicolon = false;
        }
    }

    fn print_flow_property_key(&mut self, key: &PropertyKey<'_>, computed: bool, ctx: Context) {
        if computed {
            self.print_ascii_byte(b'[');
            key.print(self, ctx);
            self.print_ascii_byte(b']');
            return;
        }
        match key {
            PropertyKey::StaticIdentifier(key) => key.print(self, ctx),
            PropertyKey::PrivateIdentifier(key) => key.print(self, ctx),
            PropertyKey::StringLiteral(key) => self.print_string_literal(key, false),
            key => key.to_expression().print_expr(self, Precedence::Comma, ctx),
        }
    }

    fn print_flow_variance(&mut self, readonly: bool, writeonly: bool) {
        if readonly {
            self.print_ascii_byte(b'+');
        } else if writeonly {
            self.print_ascii_byte(b'-');
        }
    }

    fn print_flow_type_list<T: Gen>(&mut self, items: &[T], ctx: Context) {
        for (index, item) in items.iter().enumerate() {
            if index != 0 {
                self.print_comma();
                self.print_soft_space();
            }
            item.print(self, ctx);
        }
    }

    /// `<T>(this: C, a: A, ...rest: R)`
    fn print_flow_function_signature(&mut self, ty: &FlowFunctionType<'_>, ctx: Context) {
        if let Some(type_parameters) = &ty.type_parameters {
            type_parameters.print(self, ctx);
        }
        self.print_ascii_byte(b'(');
        let mut first = true;
        if let Some(this_param) = &ty.this_param {
            this_param.print(self, ctx);
            first = false;
        }
        for param in &ty.params {
            if !first {
                self.print_comma();
                self.print_soft_space();
            }
            param.print(self, ctx);
            first = false;
        }
        if let Some(rest) = &ty.rest {
            if !first {
                self.print_comma();
                self.print_soft_space();
            }
            self.print_ellipsis();
            rest.print(self, ctx);
        }
        self.print_ascii_byte(b')');
    }

    /// A method-style function type: `<T>(a: A): R`
    fn print_flow_method_type(&mut self, ty: &TSType<'_>, ctx: Context) {
        let TSType::FlowFunctionType(function) = ty else {
            self.print_colon();
            self.print_soft_space();
            ty.print(self, ctx);
            return;
        };
        self.print_flow_function_signature(function, ctx);
        self.print_colon();
        self.print_soft_space();
        function.return_type.print(self, ctx);
    }

    fn print_flow_object_members(&mut self, members: &[TSSignature<'_>], ctx: Context) {
        for (index, member) in members.iter().enumerate() {
            if index != 0 {
                self.print_comma();
                self.print_soft_newline();
            }
            self.print_leading_comments(member.node_id());
            self.print_indent();
            member.print(self, ctx);
        }
    }
}

impl Gen for FlowNullableType<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if p.last_byte() == Some(b'?') {
            p.print_hard_space();
        }
        p.print_ascii_byte(b'?');
        p.wrap(
            parenthesize_check_type_of_postfix_type(&self.type_annotation),
            |p| {
                self.type_annotation.print(p, ctx);
            },
        );
    }
}

impl Gen for FlowFunctionType<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if self.hook {
            p.print_str("hook ");
        }
        p.print_flow_function_signature(self, ctx);
        p.print_soft_space();
        p.print_str("=>");
        p.print_soft_space();
        self.return_type.print(p, ctx);
    }
}

impl Gen for FlowFunctionTypeParameter<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if let Some(name) = &self.name {
            name.print(p, ctx);
            if self.optional {
                p.print_ascii_byte(b'?');
            }
            p.print_colon();
            p.print_soft_space();
        }
        self.type_annotation.print(p, ctx);
    }
}

impl Gen for FlowComponentType<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_str("component");
        if let Some(type_parameters) = &self.type_parameters {
            type_parameters.print(p, ctx);
        }
        p.print_ascii_byte(b'(');
        p.print_flow_type_list(&self.params, ctx);
        if let Some(rest) = &self.rest {
            if !self.params.is_empty() {
                p.print_comma();
                p.print_soft_space();
            }
            rest.print(p, ctx);
        }
        p.print_ascii_byte(b')');
        if let Some(renders) = &self.renders {
            p.print_hard_space();
            renders.print(p, ctx);
        }
    }
}

impl Gen for FlowComponentParameterName<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        match self {
            Self::Identifier(name) => name.print(p, ctx),
            Self::StringLiteral(name) => p.print_string_literal(name, false),
        }
    }
}

impl Gen for FlowComponentTypeParameter<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        self.name.print(p, ctx);
        if self.optional {
            p.print_ascii_byte(b'?');
        }
        p.print_colon();
        p.print_soft_space();
        self.type_annotation.print(p, ctx);
    }
}

impl Gen for FlowComponentTypeRestParameter<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_ellipsis();
        if let Some(argument) = &self.argument {
            argument.print(p, ctx);
            if self.optional {
                p.print_ascii_byte(b'?');
            }
            p.print_colon();
            p.print_soft_space();
        }
        self.type_annotation.print(p, ctx);
    }
}

impl Gen for FlowRendersType<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_str(self.operator.as_str());
        p.print_hard_space();
        p.wrap(
            parenthesize_check_type_of_postfix_type(&self.type_annotation),
            |p| {
                self.type_annotation.print(p, ctx);
            },
        );
    }
}

impl Gen for FlowObjectType<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.add_source_mapping(self.span);
        p.print_str(if self.exact { "{|" } else { "{" });
        if self.members.is_empty() && !self.inexact {
            p.print_str(if self.exact { "|}" } else { "}" });
            return;
        }
        p.print_soft_newline();
        p.indent();
        p.print_flow_object_members(&self.members, ctx);
        if self.inexact {
            if !self.members.is_empty() {
                p.print_comma();
                p.print_soft_newline();
            }
            p.print_indent();
            p.print_ellipsis();
        }
        p.print_soft_newline();
        p.dedent();
        p.print_indent();
        p.print_str(if self.exact { "|}" } else { "}" });
    }
}

impl Gen for FlowInterfaceType<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_str("interface");
        if !self.extends.is_empty() {
            p.print_str(" extends ");
            p.print_list(&self.extends, ctx);
        }
        p.print_soft_space();
        p.print_curly_braces(self.body.span, self.body.body.is_empty(), |p| {
            if !self.body.body.is_empty() {
                p.print_flow_object_members(&self.body.body, ctx);
                p.print_soft_newline();
            }
        });
    }
}

impl Gen for FlowOptionalIndexedAccessType<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        self.object_type.print(p, ctx);
        if self.optional {
            p.print_str("?.");
        }
        p.print_ascii_byte(b'[');
        self.index_type.print(p, ctx);
        p.print_ascii_byte(b']');
    }
}

impl Gen for FlowObjectTypeProperty<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if let Some(accessibility) = self.accessibility {
            p.print_str(accessibility.as_str());
            p.print_hard_space();
        }
        if self.r#static {
            p.print_str("static ");
        }
        if self.r#abstract {
            p.print_str("abstract ");
        }
        if self.r#override {
            p.print_str("override ");
        }
        if self.proto {
            p.print_str("proto ");
        }
        p.print_flow_variance(self.readonly, self.writeonly);
        match self.kind {
            FlowObjectTypePropertyKind::Init => {}
            FlowObjectTypePropertyKind::Get => p.print_str("get "),
            FlowObjectTypePropertyKind::Set => p.print_str("set "),
        }
        p.print_flow_property_key(&self.key, self.computed, ctx);
        if self.optional {
            p.print_ascii_byte(b'?');
        }
        let Some(value) = &self.value else { return };
        if self.method || self.kind != FlowObjectTypePropertyKind::Init {
            p.print_flow_method_type(value, ctx);
        } else {
            p.print_colon();
            p.print_soft_space();
            value.print(p, ctx);
        }
    }
}

impl Gen for FlowObjectTypeSpreadProperty<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_ellipsis();
        self.argument.print(p, ctx);
    }
}

impl Gen for FlowObjectTypeIndexer<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if self.r#static {
            p.print_str("static ");
        }
        p.print_flow_variance(self.readonly, self.writeonly);
        p.print_ascii_byte(b'[');
        if let Some(id) = &self.id {
            id.print(p, ctx);
            p.print_colon();
            p.print_soft_space();
        }
        self.key.print(p, ctx);
        p.print_ascii_byte(b']');
        if self.optional {
            p.print_ascii_byte(b'?');
        }
        p.print_colon();
        p.print_soft_space();
        self.value.print(p, ctx);
    }
}

impl Gen for FlowObjectTypeCallProperty<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if self.r#static {
            p.print_str("static ");
        }
        p.print_flow_function_signature(&self.value, ctx);
        p.print_colon();
        p.print_soft_space();
        self.value.return_type.print(p, ctx);
    }
}

impl Gen for FlowObjectTypeInternalSlot<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if self.r#static {
            p.print_str("static ");
        }
        p.print_str("[[");
        self.id.print(p, ctx);
        p.print_str("]]");
        if self.optional {
            p.print_ascii_byte(b'?');
        }
        if self.method {
            p.print_flow_method_type(&self.value, ctx);
        } else {
            p.print_colon();
            p.print_soft_space();
            self.value.print(p, ctx);
        }
    }
}

impl Gen for FlowOpaqueTypeDeclaration<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        p.print_str("opaque type ");
        self.id.print(p, ctx);
        if let Some(type_parameters) = &self.type_parameters {
            type_parameters.print(p, ctx);
        }
        if let Some(bound) = &self.legacy_upper_bound {
            p.print_colon();
            p.print_soft_space();
            bound.print(p, ctx);
        }
        if let Some(bound) = &self.lower_bound {
            p.print_str(" super ");
            bound.print(p, ctx);
        }
        if let Some(bound) = &self.upper_bound {
            p.print_str(" extends ");
            bound.print(p, ctx);
        }
        if let Some(impl_type) = &self.impl_type {
            p.print_soft_space();
            p.print_equal();
            p.print_soft_space();
            impl_type.print(p, ctx);
        }
    }
}

impl Gen for FlowDeclareClass<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        if self.r#abstract {
            p.print_str("abstract ");
        }
        p.print_str("class ");
        self.id.print(p, ctx);
        if let Some(type_parameters) = &self.type_parameters {
            type_parameters.print(p, ctx);
        }
        if let Some(extends) = &self.extends {
            p.print_str(" extends ");
            extends.print(p, ctx);
        }
        if !self.mixins.is_empty() {
            p.print_str(" mixins ");
            p.print_list(&self.mixins, ctx);
        }
        if !self.implements.is_empty() {
            p.print_str(" implements ");
            p.print_list(&self.implements, ctx);
        }
        p.print_soft_space();
        p.print_curly_braces(self.body.span, self.body.body.is_empty(), |p| {
            if !self.body.body.is_empty() {
                p.print_flow_object_members(&self.body.body, ctx);
                p.print_soft_newline();
            }
        });
    }
}

impl Gen for FlowDeclareClassExtends<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        match self {
            Self::TSInterfaceHeritage(heritage) => heritage.print(p, ctx),
            Self::FlowDeclareClassExtendsCall(call) => call.print(p, ctx),
        }
    }
}

impl Gen for FlowDeclareClassExtendsCall<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        self.callee.print(p, ctx);
        if let Some(type_arguments) = &self.type_arguments {
            type_arguments.print(p, ctx);
        }
        p.print_ascii_byte(b'(');
        self.argument.print(p, ctx);
        p.print_ascii_byte(b')');
    }
}

impl Gen for FlowDeclareFunction<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        p.print_str(if self.type_annotation.hook {
            "hook "
        } else {
            "function "
        });
        self.id.print(p, ctx);
        p.print_flow_function_signature(&self.type_annotation, ctx);
        p.print_colon();
        p.print_soft_space();
        self.type_annotation.return_type.print(p, ctx);
    }
}

impl Gen for FlowDeclareModuleExports<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        p.print_str("declare module.exports");
        p.print_colon();
        p.print_soft_space();
        self.type_annotation.print(p, ctx);
    }
}

impl Gen for FlowComponentDeclaration<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        p.add_source_mapping(self.span);
        if self.r#async {
            p.print_str("async ");
        }
        p.print_str("component ");
        self.id.print(p, ctx);
        if let Some(type_parameters) = &self.type_parameters {
            type_parameters.print(p, ctx);
        }
        p.print_ascii_byte(b'(');
        self.params.print(p, ctx);
        p.print_ascii_byte(b')');
        if let Some(renders) = &self.renders {
            p.print_hard_space();
            renders.print(p, ctx);
        }
        if let Some(body) = &self.body {
            p.print_soft_space();
            body.print(p, ctx);
        }
    }
}

impl Gen for FlowComponentParameters<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_list(&self.items, ctx);
        if let Some(rest) = &self.rest {
            if !self.items.is_empty() {
                p.print_comma();
                p.print_soft_space();
            }
            rest.print(p, ctx);
        }
    }
}

impl Gen for FlowComponentParameter<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if !self.shorthand {
            self.name.print(p, ctx);
            p.print_str(" as ");
        }
        self.local.print(p, ctx);
        if self.optional {
            p.print_ascii_byte(b'?');
        }
        if let Some(type_annotation) = &self.type_annotation {
            p.print_colon();
            p.print_soft_space();
            type_annotation.print(p, ctx);
        }
        if let Some(initializer) = &self.initializer {
            p.print_soft_space();
            p.print_equal();
            p.print_soft_space();
            initializer.print_expr(p, Precedence::Comma, ctx);
        }
    }
}

impl Gen for FlowComponentRestParameter<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_ellipsis();
        self.argument.print(p, ctx);
        if self.optional {
            p.print_ascii_byte(b'?');
        }
        if let Some(type_annotation) = &self.type_annotation {
            p.print_colon();
            p.print_soft_space();
            type_annotation.print(p, ctx);
        }
    }
}

impl Gen for FlowTypeCastExpression<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_ascii_byte(b'(');
        self.expression.print_expr(p, Precedence::Comma, ctx);
        p.print_colon();
        p.print_soft_space();
        self.type_annotation.print(p, ctx);
        p.print_ascii_byte(b')');
    }
}

impl GenExpr for FlowRecordExpression<'_> {
    fn gen_expr(&self, p: &mut Codegen, _precedence: Precedence, ctx: Context) {
        self.constructor.print_expr(p, Precedence::Member, ctx);
        if let Some(type_arguments) = &self.type_arguments {
            type_arguments.print(p, ctx);
        }
        p.print_soft_space();
        self.properties.print_expr(p, Precedence::Lowest, ctx);
    }
}

impl Gen for FlowMatchExpression<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        p.print_str("match");
        p.print_soft_space();
        p.print_ascii_byte(b'(');
        self.argument.print_expr(p, Precedence::Lowest, ctx);
        p.print_ascii_byte(b')');
        p.print_soft_space();
        p.print_curly_braces(self.span, self.cases.is_empty(), |p| {
            for case in &self.cases {
                p.print_indent();
                case.print(p, ctx);
                p.print_comma();
                p.print_soft_newline();
            }
        });
    }
}

impl Gen for FlowMatchExpressionCase<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        self.pattern.print(p, ctx);
        print_flow_match_guard(p, self.guard.as_ref(), ctx);
        p.print_soft_space();
        p.print_str("=>");
        p.print_soft_space();
        self.body.print_expr(p, Precedence::Comma, ctx);
    }
}

impl Gen for FlowMatchStatement<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        p.add_source_mapping(self.span);
        p.print_str("match");
        p.print_soft_space();
        p.print_ascii_byte(b'(');
        self.argument.print_expr(p, Precedence::Lowest, ctx);
        p.print_ascii_byte(b')');
        p.print_soft_space();
        p.print_curly_braces(self.span, self.cases.is_empty(), |p| {
            for case in &self.cases {
                p.print_indent();
                case.print(p, ctx);
            }
        });
        p.needs_semicolon = false;
    }
}

impl Gen for FlowMatchStatementCase<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        self.pattern.print(p, ctx);
        print_flow_match_guard(p, self.guard.as_ref(), ctx);
        p.print_soft_space();
        p.print_str("=>");
        p.print_body(&self.body, ctx);
        p.print_statement_trailing_comments(self.node_id());
        p.print_statement_newline();
    }
}

fn print_flow_match_guard(p: &mut Codegen, guard: Option<&Expression<'_>>, ctx: Context) {
    if let Some(guard) = guard {
        p.print_str(" if");
        p.print_soft_space();
        p.print_ascii_byte(b'(');
        guard.print_expr(p, Precedence::Lowest, ctx);
        p.print_ascii_byte(b')');
    }
}

impl Gen for FlowMatchPattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        match self {
            Self::Wildcard(_) => p.print_ascii_byte(b'_'),
            Self::NumericLiteral(lit) => lit.print_expr(p, Precedence::Lowest, ctx),
            Self::BigIntLiteral(lit) => lit.print_expr(p, Precedence::Lowest, ctx),
            Self::StringLiteral(lit) => lit.print(p, ctx),
            Self::BooleanLiteral(lit) => lit.print(p, ctx),
            Self::NullLiteral(lit) => lit.print(p, ctx),
            Self::UnaryExpression(expr) => expr.print_expr(p, Precedence::Lowest, ctx),
            Self::Identifier(ident) => ident.print(p, ctx),
            Self::StaticMemberExpression(expr) => expr.print_expr(p, Precedence::Lowest, ctx),
            Self::ComputedMemberExpression(expr) => expr.print_expr(p, Precedence::Lowest, ctx),
            Self::Binding(pattern) => pattern.print(p, ctx),
            Self::Object(pattern) => pattern.print(p, ctx),
            Self::Array(pattern) => pattern.print(p, ctx),
            Self::Instance(pattern) => pattern.print(p, ctx),
            Self::Or(pattern) => pattern.print(p, ctx),
            Self::As(pattern) => pattern.print(p, ctx),
        }
    }
}

impl Gen for FlowMatchWildcardPattern {
    fn r#gen(&self, p: &mut Codegen, _ctx: Context) {
        p.print_ascii_byte(b'_');
    }
}

impl Gen for FlowMatchBindingPattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_space_before_identifier();
        p.print_str(if self.kind == VariableDeclarationKind::Let {
            "let "
        } else {
            "const "
        });
        self.id.print(p, ctx);
    }
}

impl Gen for FlowMatchObjectPattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_ascii_byte(b'{');
        p.print_soft_space();
        for (index, property) in self.properties.iter().enumerate() {
            if index != 0 {
                p.print_comma();
                p.print_soft_space();
            }
            property.print(p, ctx);
        }
        if let Some(rest) = &self.rest {
            if !self.properties.is_empty() {
                p.print_comma();
                p.print_soft_space();
            }
            rest.print(p, ctx);
        }
        p.print_soft_space();
        p.print_ascii_byte(b'}');
    }
}

impl Gen for FlowMatchObjectPatternProperty<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        if self.shorthand {
            self.pattern.print(p, ctx);
            return;
        }
        p.print_flow_property_key(&self.key, false, ctx);
        p.print_colon();
        p.print_soft_space();
        self.pattern.print(p, ctx);
    }
}

impl Gen for FlowMatchArrayPattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_ascii_byte(b'[');
        p.print_flow_type_list(&self.elements, ctx);
        if let Some(rest) = &self.rest {
            if !self.elements.is_empty() {
                p.print_comma();
                p.print_soft_space();
            }
            rest.print(p, ctx);
        }
        p.print_ascii_byte(b']');
    }
}

impl Gen for FlowMatchRestPattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        p.print_ellipsis();
        if let Some(argument) = &self.argument {
            argument.print(p, ctx);
        }
    }
}

impl Gen for FlowMatchInstancePattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        self.constructor.print_expr(p, Precedence::Member, ctx);
        p.print_soft_space();
        self.properties.print(p, ctx);
    }
}

impl Gen for FlowMatchOrPattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        for (index, pattern) in self.patterns.iter().enumerate() {
            if index != 0 {
                p.print_soft_space();
                p.print_ascii_byte(b'|');
                p.print_soft_space();
            }
            pattern.print(p, ctx);
        }
    }
}

impl Gen for FlowMatchAsPattern<'_> {
    fn r#gen(&self, p: &mut Codegen, ctx: Context) {
        self.pattern.print(p, ctx);
        p.print_str(" as ");
        match self.kind {
            Some(VariableDeclarationKind::Let) => p.print_str("let "),
            Some(_) => p.print_str("const "),
            None => {}
        }
        self.id.print(p, ctx);
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator;
    use flow_oxc_parser::Source;
    use flow_oxc_span::SourceType;

    use crate::Codegen;
    use crate::CodegenOptions;

    #[test]
    fn codegen_flow_syntax() {
        let source = "// @flow\n\
            import typeof Foo from './foo';\n\
            opaque type ID: string = string;\n\
            declare export opaque type ExportedID;\n\
            declare class C { (x: number): string; [string]: mixed; }\n\
            enum E of string { A, ... }\n\
            component App(x: ?ID) {\n\
                match (x) {\n\
                    'a' => { a(); }\n\
                    _ => { b(); }\n\
                }\n\
                return match (x) { const s => s };\n\
            }\n";
        let allocator = Allocator::default();
        let parsed = Source::from_str(source, SourceType::mjs(), &allocator).parse();
        assert!(
            parsed.diagnostics.is_empty(),
            "parse errors: {:?}",
            parsed.diagnostics
        );
        let output = Codegen::new().build(&parsed.program).code;
        assert!(output.contains("import typeof Foo"), "{output}");
        assert!(
            output.contains("opaque type ID: string = string;"),
            "{output}"
        );
        assert!(
            output.contains("declare export opaque type ExportedID;"),
            "{output}"
        );
        assert!(output.contains("declare class C"), "{output}");
        assert!(output.contains("(x: number): string"), "{output}");
        assert!(output.contains("enum E of string"), "{output}");
        assert!(output.contains("component App(x: ?ID)"), "{output}");
        assert!(output.contains("match (x)"), "{output}");
        assert!(output.contains("}\n\t\t_ => {"), "{output}");
        assert!(output.contains("}\n\t}\n"), "{output}");
        let reparsed = Source::from_str(&output, SourceType::mjs(), &allocator).parse();
        assert!(
            reparsed.diagnostics.is_empty(),
            "reparse errors: {:?}\n{output}",
            reparsed.diagnostics
        );
    }

    #[test]
    fn codegen_flow_minified_conditional_arrow() {
        for source in [
            "// @flow\na ? (b ? async(x) : (y => z)) : w;\n",
            "// @flow\na ? (b ? (x, y) : (z => w)) : q;\n",
        ] {
            let allocator = Allocator::default();
            let parsed = Source::from_str(source, SourceType::mjs(), &allocator).parse();
            assert!(
                parsed.diagnostics.is_empty(),
                "parse errors: {:?}",
                parsed.diagnostics
            );
            let output = Codegen::new()
                .with_options(CodegenOptions::minify())
                .build(&parsed.program)
                .code;
            let flow_output = format!("// @flow\n{output}");
            let reparsed = Source::from_str(&flow_output, SourceType::mjs(), &allocator).parse();
            assert!(
                reparsed.diagnostics.is_empty(),
                "reparse errors for `{output}`: {:?}",
                reparsed.diagnostics
            );
        }
    }
}
