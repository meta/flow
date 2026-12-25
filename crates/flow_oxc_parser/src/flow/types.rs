/*
 * Copyright (c) Meta Platforms, Inc. and affiliates.
 *
 * This source code is licensed under the MIT license found in the
 * LICENSE file in the root directory of this source tree.
 */

//! Flow extensions to the TypeScript type grammar.

use flow_oxc_allocator::ArenaBox;
use flow_oxc_allocator::ArenaVec;
use flow_oxc_ast::ast::*;
use flow_oxc_span::Span;

use crate::ParserConfig as Config;
use crate::ParserImpl;
use crate::lexer::Kind;

impl<'a, C: Config> ParserImpl<'a, C> {
    pub(crate) fn parse_flow_nullable_type(&mut self) -> TSType<'a> {
        let start = self.cur_start();
        let double = self.at(Kind::Question2);
        self.bump_any();
        // Unlike JSDoc `?`, Flow `?` binds more tightly than `&` and `|`,
        // while still wrapping unparenthesized function types like `?(a: T) => U`.
        let mut ty = if self.is_start_of_function_type_or_constructor_type() {
            self.parse_function_or_constructor_type()
        } else {
            self.parse_type_operator_or_higher()
        };
        if double {
            // The lexer produced one `??` token, but both prefixes have their own span.
            ty = TSType::new_flow_nullable_type(self.end_span(start + 1), ty, self);
        }
        TSType::new_flow_nullable_type(self.end_span(start), ty, self)
    }

    // Keep the plain accesses after `?.` in the same chain. A parenthesized type
    // gets its own postfix parse, even if the AST drops the parentheses.
    pub(crate) fn parse_flow_optional_indexed_access_chain(
        &mut self,
        start: u32,
        mut object: TSType<'a>,
    ) -> TSType<'a> {
        self.bump_any(); // `?.`
        let mut optional = true;
        loop {
            self.expect(Kind::LBrack);
            let index = if self.options.recover_on_fatal_error
                && let Some(recovered) = self.recover_unterminated_string_type()
            {
                recovered
            } else {
                self.parse_ts_type()
            };
            self.expect(Kind::RBrack);
            object = TSType::new_flow_optional_indexed_access_type(
                self.end_span(start),
                object,
                index,
                optional,
                self,
            );
            if !self.at(Kind::LBrack)
                || self.cur_token().is_on_new_line()
                || self.lexer.peek_token().kind() == Kind::RBrack
                || self.has_fatal_error()
            {
                return object;
            }
            optional = false;
        }
    }

    pub(crate) fn is_start_of_flow_react_type(&mut self) -> bool {
        match self.cur_src() {
            "component" | "hook" => {
                matches!(self.lexer.peek_token().kind(), Kind::LAngle | Kind::LParen)
            }
            "renders" => self.lookahead(|p| {
                p.bump_any();
                // `renders | T`, `renders & T` and `renders<T>` use the ordinary name.
                !matches!(
                    p.cur_kind(),
                    Kind::Pipe | Kind::Amp | Kind::LAngle | Kind::Dot3
                ) && p.is_start_of_type()
            }),
            _ => false,
        }
    }

    pub(crate) fn eat_flow_implies(&mut self) -> bool {
        if self.at(Kind::Ident)
            && self.cur_src() == "implies"
            && self.lookahead(|p| {
                p.bump_any();
                if !p.cur_kind().is_identifier_name() || p.cur_token().is_on_new_line() {
                    return false;
                }
                let next = p.lexer.peek_token();
                next.kind() == Kind::Is && !next.is_on_new_line()
            })
        {
            self.bump_any();
            return true;
        }
        false
    }

    pub(crate) fn parse_flow_interface_type(&mut self) -> TSType<'a> {
        let start = self.cur_start();
        self.bump_any(); // `interface`
        let extends = if self.at(Kind::Extends) {
            self.parse_ts_interface_extends_clause()
        } else {
            ArenaVec::new_in(self)
        };
        let body = self.parse_ts_interface_body();
        TSType::new_flow_interface_type(self.end_span(start), extends, body, self)
    }

    pub(crate) fn parse_flow_object_type(&mut self, opening: Span) -> TSType<'a> {
        let mut members = ArenaVec::new_in(self);
        let mut inexact = false;
        while !self.at(Kind::RCurly) && !self.has_fatal_error() {
            let start = self.cur_start();
            if self.eat(Kind::Dot3) {
                if matches!(
                    self.cur_kind(),
                    Kind::RCurly | Kind::Comma | Kind::Semicolon
                ) {
                    inexact = true;
                    self.parse_type_member_semicolon();
                    break;
                }
                let argument = self.parse_ts_type();
                members.push(TSSignature::new_flow_object_type_spread_property(
                    self.end_span(start),
                    argument,
                    self,
                ));
                self.parse_type_member_semicolon();
            } else {
                members.push(self.parse_ts_type_signature());
            }
        }
        self.expect_closing(Kind::RCurly, opening);
        let span = self.end_span(opening.start);
        if inexact {
            TSType::new_flow_object_type(span, false, true, members, self)
        } else {
            TSType::new_ts_type_literal(span, members, self)
        }
    }

    pub(crate) fn at_flow_writeonly(&self) -> bool {
        self.source_type.is_flow() && self.at(Kind::Ident) && self.cur_src() == "writeonly"
    }

    pub(crate) fn try_parse_flow_type_signature(&mut self) -> Option<TSSignature<'a>> {
        let start = self.cur_start();
        let writeonly = self.at_flow_writeonly() && {
            let next = self.lexer.peek_token();
            !next.is_on_new_line()
                && (next.kind().is_literal_property_name() || next.kind() == Kind::LBrack)
        };
        if writeonly {
            self.bump_any();
        }
        // Do not silently reinterpret an unsupported internal slot as a computed array key.
        if matches!(self.cur_kind(), Kind::LBrack | Kind::Readonly)
            && self.lexer.peek_token().kind() == Kind::LBrack
            && self.lookahead(|p| {
                p.bump(Kind::Readonly);
                p.bump_any();
                if !p.eat(Kind::LBrack) || !p.cur_kind().is_identifier_name() {
                    return false;
                }
                p.bump_any();
                p.eat(Kind::RBrack) && p.at(Kind::RBrack)
            })
        {
            return Some(self.unexpected());
        }
        if !writeonly {
            return None;
        }
        if self.eat(Kind::LBrack) {
            let id = if self.cur_kind().is_identifier_name()
                && self.lexer.peek_token().kind() == Kind::Colon
            {
                let id = self.parse_known_identifier_name();
                self.bump_any(); // `:`
                Some(id)
            } else {
                None
            };
            let key = self.parse_ts_type();
            self.expect(Kind::RBrack);
            let optional = self.eat(Kind::Question);
            self.expect(Kind::Colon);
            let value = self.parse_ts_type();
            self.parse_type_member_semicolon();
            return Some(TSSignature::FlowObjectTypeIndexer(
                FlowObjectTypeIndexer::boxed(
                    self.end_span(start),
                    id,
                    key,
                    value,
                    optional,
                    false,
                    false,
                    true,
                    self,
                ),
            ));
        }
        let key = self.parse_property_name();
        let computed = key.is_computed();
        let optional = self.eat(Kind::Question);
        self.expect(Kind::Colon);
        let value = self.parse_ts_type();
        self.parse_type_member_semicolon();
        Some(TSSignature::new_flow_object_type_property(
            self.end_span(start),
            key,
            computed,
            Some(value),
            FlowObjectTypePropertyKind::Init,
            optional,
            false,
            false,
            false,
            false,
            true,
            false,
            false,
            None,
            self,
        ))
    }

    pub(crate) fn parse_flow_call_property(
        &mut self,
        start: u32,
        r#static: bool,
    ) -> ArenaBox<'a, FlowObjectTypeCallProperty<'a>> {
        let fn_start = self.cur_start();
        let type_parameters = self.parse_ts_type_parameters();
        self.expect(Kind::LParen);
        let mut this_param = None;
        let mut params = ArenaVec::new_in(self);
        let mut rest = None;
        while !self.at(Kind::RParen) && !self.has_fatal_error() {
            if this_param.is_none()
                && params.is_empty()
                && self.at(Kind::This)
                && self.lexer.peek_token().kind() == Kind::Colon
            {
                let tp_start = self.cur_start();
                let this_span = self.cur_token().span();
                self.bump_any(); // `this`
                let type_annotation = self.parse_ts_type_annotation();
                this_param = Some(TSThisParameter::boxed(
                    self.end_span(tp_start),
                    this_span,
                    type_annotation,
                    self,
                ));
            } else if self.at(Kind::Dot3) {
                let p_start = self.cur_start();
                self.bump_any(); // `...`
                let param = self.parse_flow_call_property_param(p_start);
                rest = Some(self.alloc(param));
                self.bump(Kind::Comma);
                break;
            } else {
                let p_start = self.cur_start();
                params.push(self.parse_flow_call_property_param(p_start));
            }
            if !self.eat(Kind::Comma) {
                break;
            }
        }
        self.expect(Kind::RParen);
        let return_type = self.parse_return_type(Kind::Colon);
        let fn_span = self.end_span(fn_start);
        self.parse_type_member_semicolon();
        let value = FlowFunctionType::boxed(
            fn_span,
            type_parameters,
            this_param,
            params,
            rest,
            return_type,
            false,
            self,
        );
        FlowObjectTypeCallProperty::boxed(self.end_span(start), value, r#static, self)
    }

    fn parse_flow_call_property_param(&mut self, start: u32) -> FlowFunctionTypeParameter<'a> {
        let is_labeled = self.cur_kind().is_identifier_name()
            && self.lookahead(|p| {
                p.bump_any();
                p.bump(Kind::Question);
                p.at(Kind::Colon)
            });
        if is_labeled {
            let is_this = self.at(Kind::This);
            let name = self.parse_identifier_name();
            if is_this {
                self.error(crate::diagnostics::unexpected_token(name.span));
            }
            let optional = self.eat(Kind::Question);
            self.expect(Kind::Colon);
            let ty = self.parse_ts_type();
            FlowFunctionTypeParameter::new(self.end_span(start), Some(name), ty, optional, self)
        } else {
            let ty = self.parse_ts_type();
            FlowFunctionTypeParameter::new(self.end_span(start), None, ty, false, self)
        }
    }

    pub(crate) fn parse_flow_tuple_type(
        &mut self,
        opening: Span,
        mut parse_element: impl FnMut(&mut Self) -> TSTupleElement<'a>,
    ) -> TSType<'a> {
        let mut elements = ArenaVec::new_in(self);
        let mut inexact = false;
        while !self.at(Kind::RBrack) && !self.has_fatal_error() {
            if self.at(Kind::Dot3)
                && matches!(self.lexer.peek_token().kind(), Kind::RBrack | Kind::Comma)
            {
                self.bump_any();
                self.bump(Kind::Comma);
                inexact = true;
                break;
            }
            let start = self.cur_start();
            let readonly = self.at(Kind::Readonly);
            let writeonly = self.at_flow_writeonly();
            // `readonly T[]` is an ordinary type, and `readonly:` is a label.
            let modified = (readonly || writeonly)
                && self.lookahead(|p| {
                    p.bump_any();
                    if !p.cur_kind().is_identifier_name() {
                        return false;
                    }
                    p.bump_any();
                    p.bump(Kind::Question);
                    p.at(Kind::Colon)
                });
            if modified {
                self.bump_any();
            }
            let mut element = parse_element(self);
            if modified && let TSTupleElement::TSNamedTupleMember(member) = &mut element {
                member.span.start = start;
                member.readonly = readonly;
                member.writeonly = writeonly;
            }
            elements.push(element);
            if !self.eat(Kind::Comma) {
                break;
            }
        }
        self.expect_closing(Kind::RBrack, opening);
        let mut tuple = TSTupleType::boxed(self.end_span(opening.start), elements, self);
        tuple.inexact = inexact;
        TSType::TSTupleType(tuple)
    }
}

#[cfg(test)]
mod tests {
    use flow_oxc_allocator::Allocator;
    use flow_oxc_span::SourceType;

    use crate::Parser;

    #[test]
    fn flow_mapped_type_trailing_comma() {
        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        for source in [
            "type A = {[K in keyof O]: T,};",
            "type B = {[K in keyof O]: T;};",
            "type C = {[K in keyof O]: T};",
            "type D = {readonly [K in keyof O]?: T,};",
            "type E = {writeonly [K in keyof O]: T,};",
            "type EPlus = {+writeonly [K in keyof O]: T,};",
            "type EMinus = {-writeonly [K in keyof O]: T,};",
            "type F = {+readonly [K in keyof O]: T,};",
            "type G = {-readonly [K in keyof O]: T,};",
            "type H = {\n  [K in keyof O]: T, // comment\n};",
        ] {
            let ret = Parser::new(&allocator, source, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for {source}, got: {:?}",
                ret.diagnostics
            );
        }

        for invalid_flow in [
            "type Bad1 = {[K in keyof O]: T,;};",
            "type Bad2 = {[K in keyof O]: T;,};",
            "type Bad3 = {[K in keyof O]: T,,};",
        ] {
            let ret = Parser::new(&allocator, invalid_flow, flow).parse();
            assert!(
                !ret.diagnostics.is_empty(),
                "expected parse error for {invalid_flow}"
            );
        }

        let ts = SourceType::ts();
        let ret = Parser::new(&allocator, "type TsBad = {[K in keyof O]: T,};", ts).parse();
        assert!(
            !ret.diagnostics.is_empty(),
            "TypeScript mapped type should still reject trailing comma"
        );
    }

    #[test]
    fn flow_call_type_arguments_react_and_renders() {
        use flow_oxc_ast::ast::Expression;
        use flow_oxc_ast::ast::Statement;
        use flow_oxc_ast::ast::TSType;

        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        for (source, check) in [
            (
                "ModuleResource.read<component(xstyle?: StaticStyles<>)>(injectedStories);",
                (|ty: &TSType<'_>| matches!(ty, TSType::FlowComponentType(_)))
                    as fn(&TSType<'_>) -> bool,
            ),
            (
                "BootloaderResource.read<component(...RouteResourceProps)>(resource);",
                |ty| matches!(ty, TSType::FlowComponentType(_)),
            ),
            ("jest.requireActual<component<T>(x: T)>(m);", |ty| {
                matches!(ty, TSType::FlowComponentType(_))
            }),
            (
                "jest.requireActual<hook () => ChatContextValue>('mod');",
                |ty| matches!(ty, TSType::FlowFunctionType(_)),
            ),
            ("jest.requireActual<hook <T>(x: T) => T>('mod');", |ty| {
                matches!(ty, TSType::FlowFunctionType(_))
            }),
            ("useState<renders GeoStep>(init);", |ty| {
                matches!(ty, TSType::FlowRendersType(_))
            }),
            ("useState<renders? GeoStep>(init);", |ty| {
                matches!(ty, TSType::FlowRendersType(_))
            }),
            ("useState<renders* GeoStep>(init);", |ty| {
                matches!(ty, TSType::FlowRendersType(_))
            }),
            ("useState<renders?? GeoStep>(init);", |ty| {
                matches!(ty, TSType::FlowRendersType(_))
            }),
            ("useState<Obj?.['key']>(init);", |ty| {
                matches!(ty, TSType::FlowOptionalIndexedAccessType(_))
            }),
            ("fn<A.B?.[K]>(x);", |ty| {
                matches!(ty, TSType::FlowOptionalIndexedAccessType(_))
            }),
        ] {
            let ret = Parser::new(&allocator, source, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for {source}, got: {:?}",
                ret.diagnostics
            );
            let Statement::ExpressionStatement(stmt) = &ret.program.body[0] else {
                panic!("expected ExpressionStatement for {source}");
            };
            let Expression::CallExpression(call) = &stmt.expression else {
                panic!(
                    "expected CallExpression (not comparison misparse) for {source}, got {:?}",
                    stmt.expression
                );
            };
            let type_args = call
                .type_arguments
                .as_ref()
                .unwrap_or_else(|| panic!("expected type_arguments for {source}"));
            assert_eq!(
                type_args.params.len(),
                1,
                "expected 1 type arg for {source}"
            );
            assert!(
                check(&type_args.params[0]),
                "unexpected type arg AST for {source}: {:?}",
                type_args.params[0]
            );
        }

        // Plain relational comparisons with variables named `component` / `renders` must still parse.
        for cmp in [
            "a < component(b);",
            "a < component(b) > c;",
            "a < renders * b;",
            "a < renders * b > c;",
            "if (a < component) {}",
            "a < b?.c;",
        ] {
            let ret = Parser::new(&allocator, cmp, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for {cmp}, got: {:?}",
                ret.diagnostics
            );
        }
    }

    #[test]
    fn flow_parenthesized_match_expression() {
        use flow_oxc_ast::ast::Expression;
        use flow_oxc_ast::ast::Statement;

        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        for source in [
            "const x = (match (a) { 1 => 2, _ => 3 });",
            "const x = cond ? <A /> : (match (v) { 'a' => <B />, _ => null });",
            "const x = (a, match (b) { 1 => 2 });",
            "const x = (match (b) { 1 => 2 }, a);",
            "const x = ((match (a) { 1 => 2 }) + 1);",
            "const x = (match (a) { 1 => 2 } as number);",
            "async(match (a) { 1 => 2 });",
            "const x = (match(a));",
            "const f = (match) => match;",
            "const g = (match = 1) => match;",
            "const h = (match: number) => match;",
        ] {
            let ret = Parser::new(&allocator, source, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for {source}, got: {:?}",
                ret.diagnostics
            );
        }

        let ret = Parser::new(&allocator, "(match (a) { 1 => 2 });", flow).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        let Statement::ExpressionStatement(stmt) = &ret.program.body[0] else {
            panic!("expected ExpressionStatement");
        };
        let Expression::ParenthesizedExpression(paren) = &stmt.expression else {
            panic!(
                "expected ParenthesizedExpression, got {:?}",
                stmt.expression
            );
        };
        assert!(
            matches!(paren.expression, Expression::FlowMatchExpression(_)),
            "expected FlowMatchExpression, got {:?}",
            paren.expression
        );

        let pure_ret = Parser::new(&allocator, "(/*#__PURE__*/ match(a));", flow).parse();
        assert!(
            pure_ret.diagnostics.is_empty(),
            "{:?}",
            pure_ret.diagnostics
        );
        let Statement::ExpressionStatement(pure_stmt) = &pure_ret.program.body[0] else {
            panic!("expected ExpressionStatement");
        };
        let Expression::ParenthesizedExpression(pure_paren) = &pure_stmt.expression else {
            panic!("expected ParenthesizedExpression");
        };
        let Expression::CallExpression(call) = &pure_paren.expression else {
            panic!("expected CallExpression");
        };
        assert!(
            call.pure,
            "expected /*#__PURE__*/ to be preserved on (match(a))"
        );
    }

    #[test]
    fn flow_type_arguments_trailing_comma() {
        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        for source in [
            "type A = Foo<string,>;",
            "const x = f<number,>(1);",
            "const y = new Bar<string, number,>();",
        ] {
            let ret = Parser::new(&allocator, source, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for {source}, got: {:?}",
                ret.diagnostics
            );
        }

        let ts = SourceType::ts();
        let ret = Parser::new(&allocator, "type A = Foo<string,>;", ts).parse();
        assert!(
            !ret.diagnostics.is_empty(),
            "TypeScript type arguments should still reject trailing comma"
        );
    }

    #[test]
    fn flow_comment_attachment() {
        use flow_oxc_ast::ast::Declaration;
        use flow_oxc_ast::ast::Statement;
        use flow_oxc_ast::ast::TSType;

        use crate::FlowCommentSyntaxMode;
        use crate::ParseOptions;

        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);

        // Comments inside Flow hook types, TS/Flow function types with `this_param`,
        // shorthand `FlowComponentParameter` and `FlowMatchObjectPatternProperty`,
        // and inner escaped block comments inside Flow comment syntax all attach cleanly.
        let src = "type H = hook (/* h_lead */ x: number) => void;\ntype F = (/* this_lead */ this: C, /* x_lead */ x: number) => void;\nfunction g(/* a_lead */ a: number) {}\n";
        let ret = Parser::new(&allocator, src, flow).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        assert_eq!(ret.program.comments.len(), 4);
        let Statement::TSTypeAliasDeclaration(hook_alias) = &ret.program.body[0] else {
            panic!("expected TSTypeAliasDeclaration");
        };
        let TSType::FlowFunctionType(hook_ft) = &hook_alias.type_annotation else {
            panic!("expected FlowFunctionType");
        };
        let Statement::TSTypeAliasDeclaration(fn_alias) = &ret.program.body[1] else {
            panic!("expected TSTypeAliasDeclaration");
        };
        let TSType::TSFunctionType(fn_ft) = &fn_alias.type_annotation else {
            panic!("expected TSFunctionType");
        };
        let Statement::FunctionDeclaration(func) = &ret.program.body[2] else {
            panic!("expected FunctionDeclaration");
        };
        assert_eq!(
            ret.program.comments[0].node_id.get(),
            Some(hook_ft.params[0].node_id())
        );
        assert_eq!(
            ret.program.comments[1].node_id.get(),
            Some(fn_ft.this_param.as_ref().expect("this_param").node_id())
        );
        assert_eq!(
            ret.program.comments[2].node_id.get(),
            Some(fn_ft.params.items[0].node_id())
        );
        assert_eq!(
            ret.program.comments[3].node_id.get(),
            Some(func.params.items[0].node_id())
        );

        // Shorthand `FlowComponentParameter` and `FlowMatchObjectPatternProperty`, plus inner
        // escaped block comments inside Flow comment syntax, all attach cleanly.
        let src2 = "component Foo(/* c1 */ bar: string) {\n  match (x) {\n    { /* c2 */ const foo } => {}\n  }\n}\nconst y /*: /* c3 *-/ number */ = 1;\n";
        let ret2 = Parser::new(&allocator, src2, flow)
            .with_options(ParseOptions {
                flow_comment_syntax: FlowCommentSyntaxMode::Recognize,
                ..ParseOptions::default()
            })
            .parse();
        assert!(ret2.diagnostics.is_empty(), "{:?}", ret2.diagnostics);
        assert_eq!(ret2.program.comments.len(), 3);
        for comment in &ret2.program.comments {
            assert!(
                comment.node_id.get().is_some(),
                "comment {:?} was not attached",
                comment.span.source_text(src2)
            );
        }
        let Statement::FlowComponentDeclaration(comp) = &ret2.program.body[0] else {
            panic!("expected FlowComponentDeclaration");
        };
        assert_eq!(
            ret2.program.comments[0].node_id.get(),
            Some(comp.params.items[0].node_id())
        );
        let Declaration::VariableDeclaration(_) = ret2.program.body[1].to_declaration() else {
            panic!("expected VariableDeclaration");
        };
    }

    #[test]
    fn flow_enum_numeric_string_member_names() {
        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);
        for source in [
            "enum E { '0' = 0, '1' = 1 }",
            "enum E of string { '123' = 'a' }",
        ] {
            let ret = Parser::new(&allocator, source, flow).parse();
            assert!(
                ret.diagnostics.is_empty(),
                "expected no errors for {source}, got: {:?}",
                ret.diagnostics
            );
        }

        let ts = SourceType::ts();
        let ret = Parser::new(&allocator, "enum E { '0' = 0 }", ts).parse();
        assert!(
            !ret.diagnostics.is_empty(),
            "TypeScript enum should still reject numeric string member name"
        );
    }

    #[test]
    fn flow_match_statement_pure_comment() {
        use flow_oxc_ast::ast::CommentContent;
        use flow_oxc_ast::ast::Expression;
        use flow_oxc_ast::ast::Statement;

        let allocator = Allocator::default();
        let flow = SourceType::mjs().with_flow(true);

        // Leading `/* #__PURE__ */` on a `match` statement must not stay attached to the
        // discarded provisional `CallExpression` or remain marked `CommentContent::Pure`.
        let src = "/* #__PURE__ */ match (a) { 1 => {} }\n";
        let ret = Parser::new(&allocator, src, flow).parse();
        assert!(ret.diagnostics.is_empty(), "{:?}", ret.diagnostics);
        assert_eq!(ret.program.comments.len(), 1);
        let Statement::FlowMatchStatement(stmt) = &ret.program.body[0] else {
            panic!("expected FlowMatchStatement");
        };
        assert_eq!(
            ret.program.comments[0].content,
            CommentContent::PureNotApplied
        );
        assert_eq!(ret.program.comments[0].node_id.get(), Some(stmt.node_id()));

        // Inner `/* #__PURE__ */` on a call inside the match argument still attaches to that call.
        let src2 = "match (/* #__PURE__ */ f()) { 1 => {} }\n";
        let ret2 = Parser::new(&allocator, src2, flow).parse();
        assert!(ret2.diagnostics.is_empty(), "{:?}", ret2.diagnostics);
        assert_eq!(ret2.program.comments.len(), 1);
        let Statement::FlowMatchStatement(stmt2) = &ret2.program.body[0] else {
            panic!("expected FlowMatchStatement");
        };
        let Expression::CallExpression(call) = &stmt2.argument else {
            panic!("expected CallExpression argument");
        };
        assert!(call.pure);
        assert_eq!(ret2.program.comments[0].content, CommentContent::Pure);
        assert_eq!(ret2.program.comments[0].node_id.get(), Some(call.node_id()));
    }
}
