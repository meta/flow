/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;
use flow_oxc_span::GetSpan;
use flow_oxc_span::Span;
use flow_oxc_syntax::operator::UnaryOperator;

use crate::Context;
use crate::ParserConfig as Config;
use crate::ParserImpl;
use crate::StatementContext;
use crate::diagnostics;
use crate::lexer::Kind;
use crate::modifiers::ModifierKind;
use crate::modifiers::ModifierKinds;
use crate::modifiers::Modifiers;

impl<'a, C: Config> ParserImpl<'a, C> {
    pub(crate) fn try_parse_flow_declare_statement(
        &mut self,
        start: u32,
        stmt_ctx: StatementContext,
    ) -> Option<Statement<'a>> {
        let next = self.lexer.peek_token();
        if next.is_on_new_line() {
            return None;
        }
        match next.kind() {
            Kind::Export => Some(self.parse_flow_declare_export(start, stmt_ctx)),
            Kind::Module
                if self.lookahead(|p| {
                    p.bump_any(); // `declare`
                    p.bump_any(); // `module`
                    p.eat(Kind::Dot)
                        && p.cur_src() == "exports"
                        && p.lexer.peek_token().kind() == Kind::Colon
                }) =>
            {
                Some(self.parse_flow_declare_module_exports(start, stmt_ctx))
            }
            _ => None,
        }
    }

    fn parse_flow_declare_module_exports(
        &mut self,
        start: u32,
        stmt_ctx: StatementContext,
    ) -> Statement<'a> {
        self.bump_any(); // `declare`
        self.bump_any(); // `module`
        self.expect(Kind::Dot);
        self.bump_any(); // `exports`
        let reserved_ctx = self.ctx;
        self.ctx = self.ctx.union_ambient_if(true);
        let type_annotation = self.parse_ts_type_annotation();
        self.ctx = reserved_ctx;
        let Some(type_annotation) = type_annotation else {
            return self.unexpected();
        };
        self.asi();
        let span = self.end_span(start);
        if stmt_ctx.is_single_statement() {
            self.error(diagnostics::declaration_single_statement(span));
        }
        Statement::new_flow_declare_module_exports(span, type_annotation, self)
    }

    fn parse_flow_declare_export(
        &mut self,
        start: u32,
        stmt_ctx: StatementContext,
    ) -> Statement<'a> {
        let declare_start = self.cur_start();
        self.bump_any(); // `declare`
        self.check_module_declaration(stmt_ctx);
        self.bump_any(); // `export`
        if self.source_type.is_unambiguous() && self.ctx.has_top_level() {
            self.ctx = self.ctx.and_await(true);
        }
        let module_ctx = self.ctx;
        self.ctx = self.ctx.union_ambient_if(true);
        let decl = match self.cur_kind() {
            Kind::Default => {
                let default_keyword_span = self.cur_token().span();
                self.bump_any();
                let declaration = self.parse_flow_declare_export_default_kind(declare_start);
                let export_default =
                    ExportDefaultDeclaration::boxed(self.end_span(start), declaration, self);
                if self.ctx.has_top_level() {
                    self.module_record_builder
                        .visit_export_default_declaration(&export_default, default_keyword_span);
                }
                ModuleDeclaration::ExportDefaultDeclaration(export_default)
            }
            Kind::Star => ModuleDeclaration::ExportAllDeclaration(
                self.parse_export_all_declaration(start, ImportOrExportKind::Value),
            ),
            Kind::LCurly => self.parse_export_named_specifiers(start, ImportOrExportKind::Value),
            Kind::Type if self.lexer.peek_token().kind() == Kind::LCurly => {
                self.bump_any();
                self.parse_export_named_specifiers(start, ImportOrExportKind::Type)
            }
            Kind::Type if self.lexer.peek_token().kind() == Kind::Star => {
                self.bump_any();
                ModuleDeclaration::ExportAllDeclaration(
                    self.parse_export_all_declaration(start, ImportOrExportKind::Type),
                )
            }
            _ => {
                let decl_start = self.cur_start();
                let mut modifiers = self.eat_modifiers_before_declaration();
                if let Some(existing) = modifiers.get(ModifierKind::Declare) {
                    self.error(diagnostics::modifier_already_seen(existing));
                }
                modifiers.add(ModifierKind::Declare, declare_start);
                let declaration =
                    self.parse_declaration(decl_start, &modifiers, ArenaVec::new_in(self));
                let export_decl = ExportDeclaration::boxed(self.end_span(start), declaration, self);
                if self.ctx.has_top_level() {
                    self.module_record_builder
                        .visit_export_declaration(&export_decl);
                }
                ModuleDeclaration::ExportDeclaration(export_decl)
            }
        };
        self.ctx = module_ctx;
        let stmt = Statement::from(decl);
        if stmt_ctx.is_single_statement() {
            self.error(diagnostics::declaration_single_statement(stmt.span()));
        }
        stmt
    }

    fn parse_flow_declare_export_default_kind(
        &mut self,
        declare_start: u32,
    ) -> ExportDefaultDeclarationKind<'a> {
        let decl_start = self.cur_start();
        let mut modifiers = Modifiers::new_single(ModifierKind::Declare, declare_start);
        match self.cur_kind() {
            Kind::Function => ExportDefaultDeclarationKind::FunctionDeclaration(
                self.parse_ts_declare_function(decl_start, &modifiers),
            ),
            Kind::Async
                if !self.lexer.peek_token().is_on_new_line()
                    && self.lexer.peek_token().kind() == Kind::Function =>
            {
                modifiers.add(ModifierKind::Async, self.cur_start());
                self.bump_any();
                ExportDefaultDeclarationKind::FunctionDeclaration(
                    self.parse_ts_declare_function(decl_start, &modifiers),
                )
            }
            Kind::Class => ExportDefaultDeclarationKind::ClassDeclaration(
                self.parse_class_declaration(decl_start, &modifiers, ArenaVec::new_in(self)),
            ),
            Kind::Abstract
                if !self.lexer.peek_token().is_on_new_line()
                    && self.lexer.peek_token().kind() == Kind::Class =>
            {
                modifiers.add(ModifierKind::Abstract, self.cur_start());
                self.bump_any();
                ExportDefaultDeclarationKind::ClassDeclaration(self.parse_class_declaration(
                    decl_start,
                    &modifiers,
                    ArenaVec::new_in(self),
                ))
            }
            Kind::Enum => ExportDefaultDeclarationKind::TSEnumDeclaration(
                self.parse_ts_enum_declaration(decl_start, &modifiers, false),
            ),
            Kind::Ident
                if matches!(self.cur_src(), "component" | "hook")
                    && !self.lexer.peek_token().is_on_new_line()
                    && self.lexer.peek_token().kind().is_binding_identifier() =>
            {
                match self.parse_flow_declaration(decl_start, &modifiers) {
                    Declaration::FlowComponentDeclaration(decl) => {
                        ExportDefaultDeclarationKind::FlowComponentDeclaration(decl)
                    }
                    Declaration::FlowDeclareFunction(decl) => {
                        ExportDefaultDeclarationKind::FlowDeclareFunction(decl)
                    }
                    _ => self.unexpected(),
                }
            }
            _ => {
                let ty = self.parse_ts_type();
                self.asi();
                ExportDefaultDeclarationKind::FlowDeclareDefaultType(TSTypeAnnotation::boxed(
                    ty.span(),
                    ty,
                    self,
                ))
            }
        }
    }

    pub(crate) fn at_flow_declaration(&mut self) -> bool {
        if !self.source_type.is_flow() || !self.at(Kind::Ident) {
            return false;
        }
        match self.cur_src() {
            "opaque" => {
                let next = self.lexer.peek_token();
                next.kind() == Kind::Type && !next.is_on_new_line()
            }
            "component" | "hook" | "record" => {
                let next = self.lexer.peek_token();
                next.kind().is_binding_identifier() && !next.is_on_new_line()
            }
            _ => false,
        }
    }

    pub(crate) fn parse_flow_declaration(
        &mut self,
        start: u32,
        modifiers: &Modifiers,
    ) -> Declaration<'a> {
        let declare = modifiers.contains_declare();
        let allowed = if self.cur_src() == "record" {
            ModifierKinds::none()
        } else if self.cur_src() == "opaque" || declare {
            ModifierKinds::new([ModifierKind::Declare])
        } else {
            ModifierKinds::new([ModifierKind::Async])
        };
        self.verify_modifiers(
            modifiers,
            allowed,
            true,
            diagnostics::modifier_cannot_be_used_here,
        );
        let span = Span::new(start, self.cur_token().end());
        match self.cur_src() {
            "component" => self.parse_flow_component(span, declare, modifiers.contains_async()),
            "hook" => self.parse_flow_hook(span, declare, modifiers.contains_async()),
            "opaque" => self.parse_flow_opaque_type(start, declare),
            "record" => self.parse_flow_record(start),
            _ => self.unexpected(),
        }
    }

    fn parse_flow_opaque_type(&mut self, start: u32, declare: bool) -> Declaration<'a> {
        self.bump_any(); // opaque
        self.expect(Kind::Type);
        let id_kind = self.cur_kind();
        let id = self.parse_binding_identifier();
        self.check_reserved_type_name(id_kind, id.span, "Opaque type");
        let params = self.parse_ts_type_parameters_with_variance();
        // In `super L extends U`, `extends` is a second bound, not a conditional type.
        let lower = self
            .eat(Kind::Super)
            .then(|| self.context_add(Context::DisallowConditionalTypes, Self::parse_ts_type));
        let upper = self.eat(Kind::Extends).then(|| self.parse_ts_type());
        let legacy_upper = (lower.is_none() && upper.is_none() && self.eat(Kind::Colon))
            .then(|| self.parse_ts_type());
        let implementation = (!declare
            && (!(self.ctx.has_ambient() || self.options.flow_declaration_file)
                || self.at(Kind::Eq)))
        .then(|| {
            self.expect(Kind::Eq);
            self.parse_ts_type()
        });
        self.asi();
        Declaration::new_flow_opaque_type_declaration(
            self.end_span(start),
            id,
            params,
            legacy_upper,
            lower,
            upper,
            implementation,
            declare,
            self,
        )
    }

    pub(crate) fn parse_flow_enum_body(&mut self) -> TSEnumBody<'a> {
        let start = self.cur_start();
        let explicit_type = if self.eat(Kind::Of) {
            let kind = match self.cur_src() {
                "boolean" => FlowEnumExplicitType::Boolean,
                "number" => FlowEnumExplicitType::Number,
                "string" => FlowEnumExplicitType::String,
                "symbol" => FlowEnumExplicitType::Symbol,
                "bigint" => FlowEnumExplicitType::BigInt,
                _ => return self.unexpected(),
            };
            self.bump_any();
            Some(kind)
        } else {
            None
        };
        let opening = self.cur_token().span();
        self.expect(Kind::LCurly);
        let mut members = ArenaVec::new_in(self);
        let mut has_unknown_members = false;
        while !self.has_fatal_error() && !self.at(Kind::RCurly) {
            if self.eat(Kind::Dot3) {
                has_unknown_members = true;
                break;
            }
            let member = self.parse_ts_enum_member();
            if !matches!(
                member.id,
                TSEnumMemberName::Identifier(_) | TSEnumMemberName::String(_)
            ) {
                self.error(diagnostics::flow_enum_member(member.id.span()));
            }
            if let Some(init) = &member.initializer {
                let valid = match init {
                    Expression::BooleanLiteral(_)
                    | Expression::StringLiteral(_)
                    | Expression::NumericLiteral(_)
                    | Expression::BigIntLiteral(_) => true,
                    Expression::UnaryExpression(unary) => {
                        unary.operator == UnaryOperator::UnaryNegation
                            && matches!(
                                unary.argument,
                                Expression::NumericLiteral(_) | Expression::BigIntLiteral(_)
                            )
                    }
                    _ => false,
                };
                if !valid {
                    self.error(diagnostics::flow_enum_member(init.span()));
                }
            }
            members.push(member);
            if !self.eat(Kind::Comma) {
                break;
            }
        }
        self.expect_closing(Kind::RCurly, opening);
        let mut body = TSEnumBody::new(self.end_span(start), members, self);
        body.explicit_type = explicit_type;
        body.has_unknown_members = has_unknown_members;
        body
    }
}
